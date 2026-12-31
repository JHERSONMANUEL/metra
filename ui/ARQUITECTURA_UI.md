# Arquitectura de la interfaz (`ui/`)

La carpeta `ui/` sigue la misma estructura espejo que `core/`: una carpeta por ejecutable más `ui/comun/` para lo que comparten dos o más ejecutables.

## Reglas de `ui/`

1. **Solo dibujar y reaccionar**: la interfaz no contiene reglas de negocio, fórmulas de costeo ni SQL. Toda operación de dominio vive en `core/`.
2. **Hilo de UI siempre libre**: el trabajo de base de datos, red, exportación o IA corre en Tokio (`metra_app::on_tokio`) o en hilos dedicados; la UI recibe resultados tipados y actualiza su estado.
3. **Ejecutables independientes como plugins**: cada herramienta pesada (`metra_cronograma.exe`, `metra_impresion.exe`, `metra_conversiones.exe`) es su propio proceso y se descubre junto al binario activo mediante `metra_ui::files::sibling_exe`.
4. **Traducciones centralizadas**: todos los textos viven en `ui/comun/locales/{es,en}.yml` y se verifican con el test `every_text_exists_in_both_languages` en `metra_app`.
5. **Iconos verificados**: `desktop` verifica en compilación/test (`every_icon_used_is_embedded`) que todo `IconName` usado esté embebido en los assets.
6. **IA opcional en `metra_app`**: el módulo `metra_app::ia` y `Config::ai` están detrás del feature `ia` (activado por defecto) para que futuros ejecutables ligeros puedan depender de `metra_app` con `default-features = false` sin arrastrar `reqwest` ni TLS.

## Crates de `ui/`

| Carpeta | Crate | Binario | Responsabilidad |
|---|---|---|---|
| `ui/comun/metra_ui` | `metra_ui` | — | Tema, estilos de hoja, utilidades de archivos (`write_whole`, `read_capped`, `sibling_exe`), marcas/selección y assets |
| `ui/comun/metra_app` | `metra_app` | — | `ProjectContext`, puente Tokio, `config`, `i18n`, errores en palabras, DPAPI, diálogo/lanzador de impresión, verificación previa y chat IA (`feature = "ia"`) |
| `ui/comun/locales` | — | — | Archivos `es.yml` y `en.yml` compartidos por `metra_app`, `desktop`, `ui_presupuesto` y `ui_cronograma` |
| `ui/metra/desktop` | `metra` | `metra.exe` | Ventana principal, inicio, conexión local/remota, proyectos, catálogos, configuración y lanzadores de plugins |
| `ui/metra/ui_presupuesto` | `ui_presupuesto` | — | Hoja de presupuesto, ACU, metrados y acero, gastos generales, pie, fórmula polinómica, reportes y panel IA |
| `ui/cronograma/ui_cronograma` | `ui_cronograma` | `metra_cronograma.exe` | Gantt, ruta crítica, valorizado y curva S, insumos, recursos diarios, calendario, MS Project XML e IA |
| `ui/impresion/metra_impresion` | `metra_impresion` | `metra_impresion.exe` | Print Studio: vista previa PDF en vivo, configuración de página, exportación PDF/Excel e impresión directa |
| `ui/conversiones/metra_conversiones` | `metra_conversiones` | `metra_conversiones.exe` | Ventana y modo plugin para importar Delphin `.sqlite` y exportar Delphin `.dprj` |
