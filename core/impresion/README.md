# `core/impresion`

Motor de salida e impresión exclusivo de `metra_impresion.exe` (sin interfaz).

- `metra_impresion_core`: renderizado PDF con Typst (`pdf`), exportación `.xlsx` con `rust_xlsxwriter` (`excel`), impresión nativa Windows (`printer`, `#[cfg(windows)]`) y fuentes embebidas (`assets/fonts/`). Ningún otro `.exe` enlaza Typst ni `rust_xlsxwriter`.
