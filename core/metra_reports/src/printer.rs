//! Printing on this computer (Windows): its printers, and a laid-out document sent to one of
//! them. Typst draws each page (`Laid::raster`, at the printer's resolution up to `MAX_DPI`);
//! GDI only takes the images, on the paper, orientation and copies asked for, placed from the
//! sheet's corner so the document's own margins stay exact.

use std::mem::DropGuard;

use crate::{Paper, PrintSettings, pdf::Laid};
use windows::{
    Win32::{
        Graphics::{
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDCW, DEVMODEW, DIB_RGB_COLORS, DM_COPIES, DM_ORIENTATION, DM_PAPERLENGTH, DM_PAPERSIZE, DM_PAPERWIDTH, DeleteDC, GetDeviceCaps, HDC,
                LOGPIXELSX, PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, SRCCOPY, StretchDIBits,
            },
            Printing::{ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_4W},
        },
        Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage},
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

/// Pages are drawn at the printer's resolution up to this: sharp text, and an A4 page of
/// ~35 MB instead of ~140 MB at 600 dpi.
const MAX_DPI: i32 = 300;

/// Why a job did not print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintError {
    /// No printer was named and the computer has no default one.
    NoPrinter,
    /// The printer could not be opened: renamed, removed or not reachable.
    Printer,
    /// The printer refused the job, or the user cancelled its driver's own dialog.
    Refused,
}

/// The printers of this computer and the network ones it is connected to.
pub fn printers() -> Vec<String> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut needed, mut count) = (0u32, 0u32);
    unsafe {
        // First the size, then the list; `u64`s keep its pointers aligned.
        let _ = EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut needed, &mut count);
        if needed == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), needed as usize);
        if EnumPrintersW(flags, PCWSTR::null(), 4, Some(bytes), &mut needed, &mut count).is_err() {
            return Vec::new();
        }
        let infos = std::slice::from_raw_parts(buffer.as_ptr().cast::<PRINTER_INFO_4W>(), count as usize);
        infos.iter().filter_map(|info| info.pPrinterName.to_string().ok()).collect()
    }
}

/// The printer the computer prints to by default.
pub fn default_printer() -> Option<String> {
    let mut length = 0u32;
    unsafe {
        let _ = GetDefaultPrinterW(None, &mut length);
        if length == 0 {
            return None;
        }
        let mut name = vec![0u16; length as usize];
        if !GetDefaultPrinterW(Some(PWSTR(name.as_mut_ptr())), &mut length).as_bool() {
            return None;
        }
        Some(String::from_utf16_lossy(&name[..length.saturating_sub(1) as usize]))
    }
}

/// The DEVMODE code of the papers Windows names (`DMPAPER_*`); the others are asked for by
/// their measures (`DMPAPER_USER`).
fn paper_code(paper: Paper) -> Option<i16> {
    Some(match paper {
        Paper::Letter => 1,
        Paper::Tabloid => 3,
        Paper::Legal => 5,
        Paper::A3 => 8,
        Paper::A4 => 9,
        Paper::A5 => 11,
        Paper::AnsiC => 24,
        Paper::AnsiD => 25,
        Paper::AnsiE => 26,
        Paper::B4 => 42,
        Paper::A2 => 66,
        Paper::A0 | Paper::A1 | Paper::B5 | Paper::ArchD | Paper::ArchE | Paper::Custom { .. } => return None,
    })
}

/// A paper Windows has no name for: its width and length follow, in tenths of a mm.
const DMPAPER_USER: i16 = 256;

/// The most pixels a page is drawn with (~140 MB): an A0 sheet at 300 dpi would take 560 MB.
const MAX_PIXELS: f64 = 36_000_000.;

/// The resolution a page of this size (mm) is drawn at for a printer of `printer_dpi`.
fn page_dpi(printer_dpi: i32, width_mm: f64, height_mm: f64) -> i32 {
    let square_inches = (width_mm / 25.4) * (height_mm / 25.4);
    let fits = (MAX_PIXELS / square_inches.max(1.)).sqrt() as i32;
    printer_dpi.min(MAX_DPI).min(fits).max(72)
}

const DM_OUT_BUFFER: u32 = 2;
const DM_IN_BUFFER: u32 = 8;

/// The printer's own settings with the paper, orientation and copies asked for, as its driver
/// takes them.
unsafe fn printer_mode(printer: &HSTRING, settings: &PrintSettings) -> Result<Vec<u64>, PrintError> {
    unsafe {
        let mut handle = PRINTER_HANDLE::default();
        OpenPrinterW(printer, &mut handle, None).map_err(|_| PrintError::Printer)?;
        // Closed however this ends.
        let handle = DropGuard::new(handle, |handle| {
            let _ = ClosePrinter(handle);
        });
        let size = DocumentPropertiesW(None, *handle, printer, None, None, 0);
        if size <= 0 {
            return Err(PrintError::Printer);
        }
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let mode = buffer.as_mut_ptr().cast::<DEVMODEW>();
        if DocumentPropertiesW(None, *handle, printer, Some(mode), None, DM_OUT_BUFFER) < 0 {
            return Err(PrintError::Printer);
        }
        (*mode).dmFields.0 |= DM_ORIENTATION.0 | DM_PAPERSIZE.0 | DM_COPIES.0;
        let page = &mut (*mode).Anonymous1.Anonymous1;
        page.dmOrientation = if settings.page.landscape { 2 } else { 1 };
        match paper_code(settings.page.paper) {
            Some(code) => page.dmPaperSize = code,
            None => {
                // Always portrait: the orientation above turns it.
                let (width, length) = settings.page.paper.size_mm();
                page.dmPaperSize = DMPAPER_USER;
                // Tenths of a mm in an `i16`: up to 3.27 m (the cast stops there).
                page.dmPaperWidth = (width * 10.).round() as i16;
                page.dmPaperLength = (length * 10.).round() as i16;
                (*mode).dmFields.0 |= DM_PAPERWIDTH.0 | DM_PAPERLENGTH.0;
            }
        }
        page.dmCopies = settings.copies.clamp(1, 999) as i16;
        if DocumentPropertiesW(None, *handle, printer, Some(mode), Some(mode), DM_IN_BUFFER | DM_OUT_BUFFER) < 0 {
            return Err(PrintError::Printer);
        }
        Ok(buffer)
    }
}

/// Prints `document` as `settings` say, named `name` in the printer's queue; `output` prints into
/// that file instead of on paper (a printer that writes files, as "Microsoft Print to PDF").
/// Returns the pages sent. Blocking (seconds): run it off the UI thread.
pub fn print(document: &Laid, settings: &PrintSettings, name: &str, output: Option<&std::path::Path>) -> Result<usize, PrintError> {
    let all: Vec<usize> = (0..document.page_count()).collect();
    print_pages(document, settings, name, output, &all)
}

/// Prints only the selected 0-based `pages` of `document`.
pub fn print_pages(document: &Laid, settings: &PrintSettings, name: &str, output: Option<&std::path::Path>, pages: &[usize]) -> Result<usize, PrintError> {
    let total = document.page_count();
    let selected: Vec<usize> = pages.iter().copied().filter(|&p| p < total).collect();
    if selected.is_empty() {
        return Ok(0);
    }
    let printer = settings.printer.clone().or_else(default_printer).ok_or(PrintError::NoPrinter)?;
    let printer = HSTRING::from(printer);
    unsafe {
        let mode = printer_mode(&printer, settings)?;
        let dc = CreateDCW(windows::core::w!("WINSPOOL"), &printer, PCWSTR::null(), Some(mode.as_ptr().cast::<DEVMODEW>()));
        if dc.is_invalid() {
            return Err(PrintError::Printer);
        }
        // Deleted however the job ends.
        let dc = DropGuard::new(dc, |dc| {
            let _ = DeleteDC(dc);
        });
        let name = HSTRING::from(name);
        let output = output.map(|path| HSTRING::from(path.as_os_str()));
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(name.as_ptr()),
            lpszOutput: output.as_ref().map_or(PCWSTR::null(), |path| PCWSTR(path.as_ptr())),
            ..Default::default()
        };
        if StartDocW(*dc, &info) <= 0 {
            return Err(PrintError::Refused);
        }
        // Query physical printer metrics once per job instead of on every page.
        let caps = DeviceCaps::read(*dc);
        match selected.iter().copied().try_for_each(|page| print_page(*dc, caps, document, page)) {
            Ok(()) if EndDoc(*dc) > 0 => Ok(selected.len()),
            Ok(()) => Err(PrintError::Refused),
            Err(error) => {
                AbortDoc(*dc);
                Err(error)
            }
        }
    }
}

/// Physical printer capabilities read once per job.
#[derive(Clone, Copy)]
struct DeviceCaps {
    sheet_w: i32,
    sheet_h: i32,
    offset_x: i32,
    offset_y: i32,
    dpi_x: i32,
}

impl DeviceCaps {
    unsafe fn read(dc: HDC) -> Self {
        unsafe {
            let cap = |index| GetDeviceCaps(Some(dc), index);
            Self { sheet_w: cap(PHYSICALWIDTH), sheet_h: cap(PHYSICALHEIGHT), offset_x: cap(PHYSICALOFFSETX), offset_y: cap(PHYSICALOFFSETY), dpi_x: cap(LOGPIXELSX) }
        }
    }
}

/// One page on one sheet, fitted to the physical sheet from its corner.
unsafe fn print_page(dc: HDC, caps: DeviceCaps, document: &Laid, page: usize) -> Result<(), PrintError> {
    unsafe {
        let (page_w, page_h) = document.page_mm(page);
        let dpi = page_dpi(caps.dpi_x, page_w, page_h);
        let fit = (caps.sheet_w as f64 / page_w).min(caps.sheet_h as f64 / page_h);
        let (dest_w, dest_h) = ((page_w * fit) as i32, (page_h * fit) as i32);
        let image = document.raster(page, dpi as f32);
        let (width, height) = (image.width as i32, image.height as i32);
        let bgra = image.into_bgra();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: rows from the top, as Typst gives them.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        if StartPage(dc) <= 0 {
            return Err(PrintError::Refused);
        }
        let drawn = StretchDIBits(dc, -caps.offset_x, -caps.offset_y, dest_w, dest_h, 0, 0, width, height, Some(bgra.as_ptr().cast()), &info, DIB_RGB_COLORS, SRCCOPY);
        if drawn == 0 || EndPage(dc) <= 0 {
            return Err(PrintError::Refused);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Align, Block, Column, Document, PageSetup, Row, RowStyle, Table};

    #[test]
    fn colours_are_swapped_for_gdi() {
        let raster = crate::pdf::Raster { width: 2, height: 1, rgba: vec![1, 2, 3, 255, 10, 20, 30, 255] };
        assert_eq!(raster.into_bgra(), vec![3, 2, 1, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn large_sheets_are_drawn_with_fewer_dots() {
        assert_eq!(page_dpi(600, 210., 297.), 300, "A4: the most a page is drawn at");
        assert_eq!(page_dpi(150, 210., 297.), 150, "never more than the printer has");
        let a0 = page_dpi(600, 841., 1189.);
        assert!((140..160).contains(&a0), "A0: {a0} dpi");
        let pixels = (841. / 25.4 * a0 as f64) * (1189. / 25.4 * a0 as f64);
        assert!(pixels <= MAX_PIXELS, "{pixels} pixels");
    }

    #[test]
    fn papers_windows_has_no_name_for_go_by_their_measures() {
        assert_eq!(paper_code(Paper::A4), Some(9));
        assert_eq!(paper_code(Paper::A2), Some(66));
        for paper in [Paper::A0, Paper::A1, Paper::ArchE] {
            assert_eq!(paper_code(paper), None);
            // Tenths of a mm in an `i16`.
            assert!(paper.size_mm().1 * 10. < f32::from(i16::MAX));
        }
    }

    /// The whole path on a real printer that writes a file instead of paper ("Microsoft Print
    /// to PDF", in every Windows 10 and 11): a document goes in, a PDF of its pages comes out.
    #[test]
    fn a_document_prints_to_a_file_printer() {
        let Some(printer) = printers().into_iter().find(|name| name == "Microsoft Print to PDF") else {
            eprintln!("no Microsoft Print to PDF: skipped");
            return;
        };
        let mut document = Document::new("PRUEBA", "Metra", &PageSetup::default());
        let mut table = Table::new(vec![Column::new("Item", Some(12.), Align::Left), Column::new("Descripción", None, Align::Left)]);
        table.rows = Vec::from_fn(120, |n| Row::new(RowStyle::Plain, [n.to_string(), "Concreto f'c=210 kg/cm²".into()]));
        document.blocks.push(Block::Table(table));
        let laid = crate::pdf::lay_out(&document).unwrap();

        let folder = std::env::temp_dir().join(format!("metra_reports_print_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let printed = folder.join("impreso.pdf");
        let settings = PrintSettings { printer: Some(printer), ..Default::default() };
        let pages = print(&laid, &settings, "Metra prueba", Some(&printed)).unwrap();
        assert!(pages >= 2, "120 rows: {pages} pages");
        // The spooler writes the file once the job leaves the queue.
        let started = std::time::Instant::now();
        while std::fs::metadata(&printed).map_or(true, |file| file.len() == 0) && started.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let bytes = std::fs::read(&printed).unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(bytes.starts_with(b"%PDF"), "the printer wrote a PDF");
    }
}
