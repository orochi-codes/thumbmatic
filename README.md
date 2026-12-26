<img src="Thumbmatic.png" width="96" alt="Thumbmatic">

# Thumbmatic for Windows

Download [Thumbmatic.exe](https://github.com/orochi-codes/thumbmatic/releases/latest/download/Thumbmatic.exe) and open it to install for the current user and show the settings window. Open Thumbmatic from Start to change format switches or clear the local cache. Click Apply settings after changing the switches. Closing the window leaves the registrations active. Uninstall through Windows Settings > Apps to restore the previous per-user thumbnail handlers. Windows may keep loaded files locked until sign-out.

Choose Large icons or Extra large icons in Explorer. Windows may reuse its own previously cached images. The initial bitmap fills the requested icon size up to 1024 px while preserving aspect ratio. The provider requests a cache refresh after replacing a small preview with a higher-resolution one. A fast or cached result can go straight to full quality.

The x64 Rust DLL implements IThumbnailProvider, IInitializeWithItem and IInitializeWithFile. This registration uses DisableProcessIsolation for the Thumbmatic class because the file path is required for background work and cache updates. The DLL can run inside Explorer. Up to two Rust workers process queued requests across folders and write PNGs under %LOCALAPPDATA%/Thumbmatic/Cache. Windows volume and file identifiers, file length, creation time and modification time identify each revision. A canonical path is used when the filesystem has no file identifier. Larger previews replace smaller ones and serve subsequent smaller requests. Cleanup targets seven days and 256 MiB, allowing a grace period for recent results. The latest activity file records the most recent job's filename and status.

## Supported design documents

- **Illustrator** renders the first page of a PDF-compatible AI with Windows.Data.Pdf. Legacy PostScript AI uses Ghostscript.
- **EPS** looks for an XMP JPEG or a saved TIFF preview when present, then renders the first page through Ghostscript. Without a saved preview it renders at a small size first.
- **Figma** reads thumbnail.png from local ZIP-based .fig exports. Final detail depends on the saved image. Cloud links and documents without a saved thumbnail need an export with a preview.

## Build the Windows app

Use x64 Windows, Rust with the MSVC toolchain, and the Windows 10 or 11 SDK (including rc.exe). The installer, native Win32 settings window, worker and Explorer provider are Rust binaries. Setup uses a compressed payload. The settings window uses GDI and waits for Windows messages and file notifications while idle. Place bin/gswin64c.exe, bin/gsdll64.dll and doc/COPYING from the [Ghostscript 10.08.1 Windows release](https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/tag/gs10081) under target/ghostscript. The local package uses the unmodified runtime and includes its license. [Ghostscript source](https://github.com/ArtifexSoftware/ghostpdl/tree/gs10081).

Run .\build.ps1 to create the compressed installer in target/release/Thumbmatic.exe. The installed settings app runs without an embedded installer. Updates preserve format switches, retire the previous path-based cache and remove components from superseded builds. Locked builds are retried at sign-in or when settings next opens. The settings app watches activity changes while open. Workers exit once the queue drains. To exercise the installed provider, run cargo run --release --example check -- followed by one or more file paths. The check asks Windows for a fresh thumbnail and reads the cache again after 1.4 seconds, then queries the registered COM provider directly.

## Standalone Rust command

Build in this directory with cargo build --release --locked. Run the executable with an input, an output PNG path, and an optional maximum edge from 32 to 2048 pixels. The default is 768 pixels. The output directory must exist.

    .\target\release\rust-document-preview.exe "C:\Designs\poster.psd" ".\poster-preview.png" 768

The command publishes complete PNGs at the same output path. It prints each stage after replacing the previous PNG so a caller can reload it. Use a distinct output path for each concurrent job and open the output with delete sharing when watching it on Windows.

| Stage | Output |
| --- | --- |
| placeholder | A document icon while the source is being decoded |
| thumbnail | A saved or sampled image, up to 128 pixels on its longest side |
| preview | The finished image at the requested size or smaller |
| embedded-only | The best available image stored in the document |

- **PSD and PSB** use JPEG resource 1036 or 1033 when present. The fallback skips the layer section and samples the saved composite. Raw and PackBits files can jump straight to the rows they need. ZIP streams are decoded sequentially with a two-GiB decompression budget. ZIP prediction is supported for 8-bit samples. The sampled composite covers bitmap, indexed, and 8/16-bit grayscale or RGB, with opaque pixels.
- **TIFF and BigTIFF** sample the first image through strips or tiles. Very large single-chunk images can hit decoder limits. Supported paths include packed grayscale, 8/16-bit grayscale or grayscale-alpha, RGB(A), CMYK, and 8-bit YCbCr where the decoder supports the compression and subsampling. Separate-plane TIFF is unsupported. Color conversion is approximate and does not apply ICC profiles.
- **CDR** uses the saved first-page preview or thumbnail in newer ZIP containers, or the bitmap in a supported legacy RIFF DISP chunk. Documents without a supported saved image need a vector renderer or a new save with previews enabled.

The standalone command uses Ghostscript from a Ghostscript subfolder beside the executable or from the standard Program Files installation.

## Reference investigation

Pictus 1.7.0's shell provider selects a codec, asks it to allocate at the requested thumbnail size, falls back to full-size allocation when necessary, and scales the result with Lanczos3. Its PSD codec reads raw or PackBits scanlines from the composite. Its TIFF codec uses libtiff strip and tile loaders. Pictus lists Corel Paint Shop Pro PSP support. The Rust CDR path uses CorelDRAW's own saved preview structures.

- [Pictus shell provider source](https://github.com/poppeman/Pictus/blob/v1.7.0/source/PictThumbs/cthumbprovider.cpp)
- [Pictus PSD codec source](https://github.com/poppeman/Pictus/blob/v1.7.0/source/deps/illa/c_psd.cpp)
- [Pictus TIFF codec source](https://github.com/poppeman/Pictus/blob/v1.7.0/source/deps/illa/c_tiff.cpp)
- [Adobe Photoshop file format specification](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/)
- [Corel support article on embedded previews](https://kb.corel.com/hc/en-us/articles/55561265849620-Troubleshooting-your-CorelDRAW-Corel-DESIGNER-and-Corel-PHOTO-PAINT-file-thumbnails)
- [CorelDRAW preview layout notes](https://github.hotdogc.org/storytold/craft-libs/blob/main/crates/cdr/README.md)
