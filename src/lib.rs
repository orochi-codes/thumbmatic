use std::os::windows::ffi::OsStringExt;
mod paths;
use image::DynamicImage;
use std::{
    cell::OnceCell,
    ffi::c_void,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*},
        UI::Shell::{PropertiesSystem::*, *},
    },
    core::*,
};

const CLSID: GUID = GUID::from_u128(0x1aba5061_731e_45f8_9acf_e4e1981bca86);
static COUNT: AtomicUsize = AtomicUsize::new(0);
struct Live;
impl Live {
    fn new() -> Self {
        COUNT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

#[implement(IClassFactory)]
struct Factory {
    _live: Live,
}
impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        if iid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        let provider: IThumbnailProvider = Provider {
            _live: Live::new(),
            source: OnceCell::new(),
        }
        .into();
        unsafe { provider.query(iid, out).ok() }
    }
    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            COUNT.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(
    id: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if id.is_null() || iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = std::ptr::null_mut();
        if *id != CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
    }
    let factory: IClassFactory = Factory { _live: Live::new() }.into();
    unsafe { factory.query(iid, out) }
}
#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if COUNT.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[implement(IThumbnailProvider, IInitializeWithFile, IInitializeWithItem)]
struct Provider {
    _live: Live,
    source: OnceCell<PathBuf>,
}
impl Provider_Impl {
    fn init(&self, path: PathBuf) -> Result<()> {
        if !path.is_absolute() {
            return Err(E_INVALIDARG.into());
        }
        self.source.set(path).map_err(|_| E_UNEXPECTED.into())
    }
}
impl IInitializeWithFile_Impl for Provider_Impl {
    fn Initialize(&self, name: &PCWSTR, _: u32) -> Result<()> {
        if name.is_null() {
            return Err(E_POINTER.into());
        }
        self.init(unsafe { std::ffi::OsString::from_wide(name.as_wide()) }.into())
    }
}
unsafe fn owned_path(name: PWSTR) -> Result<PathBuf> {
    if name.is_null() {
        return Err(E_FAIL.into());
    }
    let path = unsafe { std::ffi::OsString::from_wide(name.as_wide()) };
    unsafe { CoTaskMemFree(Some(name.0.cast())) };
    Ok(path.into())
}
impl IInitializeWithItem_Impl for Provider_Impl {
    fn Initialize(&self, item: Ref<IShellItem>, _: u32) -> Result<()> {
        self.init(unsafe { owned_path(item.ok()?.GetDisplayName(SIGDN_FILESYSPATH)?)? })
    }
}
// Resolve the companion from this DLL, even when Explorer hosts it.
fn worker_path() -> Result<PathBuf> {
    let mut module = HMODULE::default();
    let mut name = vec![0u16; 32768];
    let len = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(DllGetClassObject as *const () as *const u16),
            &mut module,
        )?;
        GetModuleFileNameW(Some(module), &mut name) as usize
    };
    if len == 0 || len >= name.len() {
        return Err(E_FAIL.into());
    }
    let mut path = PathBuf::from(std::ffi::OsString::from_wide(&name[..len]));
    path.set_file_name("rust-document-preview.exe");
    Ok(path)
}

fn decode(file: &Path) -> image::ImageResult<DynamicImage> {
    let mut reader = image::ImageReader::open(file)?;
    reader.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    reader.decode()
}

fn load(path: &Path, edge: u32) -> anyhow::Result<DynamicImage> {
    let base = paths::key(path, edge)?;
    let done = base.with_extension("png");
    let draft = base.with_extension("draft.png");
    let shown = base.with_extension("shown");
    if let Some(existing) = paths::cached(&base, edge) {
        match decode(&existing) {
            Ok(image) => return Ok(image),
            Err(image::ImageError::Decoding(_)) => {
                let _ = fs::remove_file(&existing);
            }
            Err(e) => return Err(e.into()),
        }
    }
    // Queue by document revision. Two workers share the backlog across folders.
    let job = base.with_extension("job");
    let mut temp = tempfile::NamedTempFile::new_in(base.parent().unwrap())?;
    use std::io::Write;
    use std::os::windows::ffi::OsStrExt;
    temp.write_all(&edge.to_le_bytes())?;
    let bytes: Vec<u8> = path
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    temp.write_all(&bytes)?;
    let guard = paths::queue_guard()?;
    if let Some(existing) = paths::cached(&base, edge) {
        drop(guard);
        return Ok(decode(&existing)?);
    }
    let active = fs::OpenOptions::new()
        .write(true)
        .open(base.with_extension("lock"))
        .is_ok_and(|lock| matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
    if !active && !job.exists() {
        temp.persist(&job)?;
    }
    if !active && paths::free_slot()?.is_some() {
        Command::new(worker_path()?)
            .arg("--explorer-worker")
            .creation_flags(0x08000000)
            .spawn()?;
    }
    drop(guard);
    for attempt in 0..550 {
        if let Ok(image) = decode(&done) {
            return Ok(image);
        }
        if draft.exists() {
            fs::write(&shown, [])?;
            if let Ok(image) = decode(&draft) {
                return Ok(image);
            }
        }
        if !job.exists() && !base.with_extension("lock").exists() {
            break;
        }
        thread::sleep(Duration::from_millis(if attempt < 60 { 2 } else { 8 }));
    }
    if !done.exists() && (job.exists() || base.with_extension("lock").exists()) {
        fs::write(&shown, [])?;
    }
    Ok(decode(&paths::cached(&base, edge).unwrap_or(done))?)
}

fn bitmap(image: DynamicImage, size: u32) -> Result<HBITMAP> {
    // The shell displays smaller bitmaps at native size, even in extra-large view.
    let size = size.min(1024);
    let image = if image.width().max(image.height()) != size {
        image.resize(size, size, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let scale = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
        pixel.0 = [scale(b), scale(g), scale(r), a];
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = pixels.width() as i32;
    info.bmiHeader.biHeight = -(pixels.height() as i32);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    unsafe {
        let bmp = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
        Ok(bmp)
    }
}

impl IThumbnailProvider_Impl for Provider_Impl {
    fn GetThumbnail(&self, cx: u32, out: *mut HBITMAP, alpha: *mut WTS_ALPHATYPE) -> Result<()> {
        if out.is_null() || alpha.is_null() || cx == 0 {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *out = HBITMAP::default();
            *alpha = WTSAT_UNKNOWN;
        }
        let path = self.source.get().ok_or(E_UNEXPECTED)?;
        let image = std::panic::catch_unwind(|| {
            load(
                path,
                if cx <= 256 {
                    256
                } else if cx <= 768 {
                    768
                } else {
                    1024
                },
            )
        })
        .map_err(|_| E_FAIL)?
        .map_err(|_| E_FAIL)?;
        let bmp = bitmap(image, cx)?;
        unsafe {
            *out = bmp;
            *alpha = WTSAT_ARGB;
        }
        Ok(())
    }
}
