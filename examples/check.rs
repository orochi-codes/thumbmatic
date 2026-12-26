use windows::{
    Win32::{
        Graphics::Gdi::*,
        System::Com::*,
        UI::Shell::{PropertiesSystem::*, *},
    },
    core::*,
};
fn main() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let id = GUID::from_u128(0x1aba5061_731e_45f8_9acf_e4e1981bca86);
        let mut args = std::env::args_os().skip(1).peekable();
        let refresh = args.peek().is_some_and(|arg| arg == "--refresh");
        if refresh {
            args.next();
        }
        for arg in args {
            let path = std::path::absolute(&arg).unwrap();
            println!("{}", path.display());
            let name = HSTRING::from(path.as_os_str());
            let item: IShellItem = SHCreateItemFromParsingName(&name, None)?;
            let cache: IThumbnailCache =
                CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER)?;
            if refresh {
                let mut bmp = None;
                let result =
                    cache.GetThumbnail(&item, 192, WTS_FORCEEXTRACTION, Some(&mut bmp), None, None);
                println!(
                    "refresh {:?} {:?}",
                    result,
                    bmp.and_then(|b| b.GetSize().ok())
                );
                SHChangeNotify(
                    SHCNE_UPDATEITEM,
                    SHCNF_PATHW,
                    Some(name.as_ptr().cast()),
                    None,
                );
                continue;
            }
            for flags in [WTS_FORCEEXTRACTION, WTS_INCACHEONLY] {
                let mut bmp = None;
                let result = cache.GetThumbnail(&item, 512, flags, Some(&mut bmp), None, None);
                println!(
                    "shell {:?} {:?} {:?}",
                    flags,
                    result,
                    bmp.and_then(|b| b.GetSize().ok())
                );
                if flags == WTS_FORCEEXTRACTION {
                    std::thread::sleep(std::time::Duration::from_millis(1400));
                }
            }
            let init: IInitializeWithFile = CoCreateInstance(&id, None, CLSCTX_INPROC_SERVER)?;
            init.Initialize(&name, 0)?;
            let provider: IThumbnailProvider = init.cast()?;
            let mut bm = HBITMAP::default();
            let mut alpha = WTSAT_UNKNOWN;
            provider.GetThumbnail(512, &mut bm, &mut alpha)?;
            let mut details = BITMAP::default();
            GetObjectW(
                bm.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut details as *mut BITMAP).cast()),
            );
            println!("provider {}x{}", details.bmWidth, details.bmHeight);
            let _ = DeleteObject(bm.into());
        }
        CoUninitialize();
        Ok(())
    }
}
