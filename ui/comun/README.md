# `ui/comun`

Componentes visuales y utilidades de aplicación compartidos por **dos o más** ejecutables.

- `metra_ui`: tema, estilos de hoja, utilidades de archivos (`write_whole`, `read_capped`, `sibling_exe`), marcas/selección y assets base.
- `metra_app`: contexto de proyecto abierto, puente Tokio (`on_tokio`), configuración (`config`), manejo de errores e `i18n`, secretos DPAPI, diálogo/lanzador de impresión (`impresion`), verificación previa (`verificar`) y chat IA común (`ia`, opcional tras el feature `ia`).
- `locales/`: traducciones compartidas (`es.yml` y `en.yml`).
