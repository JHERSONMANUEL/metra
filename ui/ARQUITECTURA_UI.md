# Arquitectura de la Interfaz (`ui/`) de BIX

Mapa completo de los **7 crates** de `ui/` (**4 librerías** + **3 ejecutables `.exe`**), su jerarquía sin ciclos, módulos internos y cómo se comunican entre procesos.

> Total actual en `ui/`: **152 archivos `.rs` · ~32 628 líneas**.

---

## 1. Grafo de dependencias y ejecutables

Todas las flechas van en **una sola dirección** (cero ciclos). Ningún crate de `core/` importa nada de `ui/`.

```mermaid
flowchart TD
    subgraph EXES["Ejecutables (.exe)"]
        desktop["desktop.exe\n(ui/desktop)"]
        imp["bix_impresion.exe\n(ui/bix_impresion)"]
        conv["bix_conversiones.exe\n(ui/bix_conversiones)"]
    end

    subgraph LIBS["Librerías UI (sin binario)"]
        pres["ui_presupuesto\n(ui/ui_presupuesto)"]
        crono["ui_cronograma\n(ui/ui_cronograma)"]
        app["bix_app\n(ui/bix_app)"]
        ui["bix_ui\n(ui/bix_ui)"]
    end

    subgraph CORE["Motor sin UI (core/)"]
        bix_core["bix_core"]
        bix_ia["bix_ia"]
        bix_reports["bix_reports"]
        bix_backup["bix_backup"]
        bix_calc["bix_calc"]
    end

    desktop --> pres
    desktop --> crono
    desktop --> app
    desktop --> ui
    desktop --> bix_backup

    pres --> crono
    pres --> app
    crono --> app

    app --> ui
    app --> bix_core
    app --> bix_ia
    app --> bix_reports

    imp --> ui
    imp --> bix_reports

    conv --> ui
    conv --> bix_backup
    conv --> bix_calc
```

### Comunicación entre procesos (`.exe` ↔ `.exe`)

```mermaid
flowchart LR
    desktop["desktop.exe"] -- "--job archivo.bixprint\n(PrintPackage + zstd)" --> imp["bix_impresion.exe\n(Typst, vista previa, PDF, Excel, GDI)"]
    desktop <-- "stdin / stdout\n(bix_backup::plugin)" --> conv["bix_conversiones.exe\n(Delphin ↔ .bix)"]
```

- **`desktop.exe` → `bix_impresion.exe`**: `bix_app::impresion` construye el `Document` (y pestañas Excel en Metrados) en `background_spawn`, guarda un `.bixprint` temporal comprimido con `zstd` y lanza `bix_impresion.exe --job <ruta>`. Así `desktop.exe` no retiene RAM de Typst ni imágenes rasterizadas. Si el `.exe` no está al lado, hace fallback automático al `PrintDialog` interno.
- **`desktop.exe` ↔ `bix_conversiones.exe`**: se comunican por tubería `stdin/stdout` usando `bix_backup::plugin`, sin arrastrar SurrealDB en el plugin.

---

## 2. Resumen de los 7 crates de `ui/`

| Crate | Tipo | Salida | Archivos | Líneas | Depende de (UI) | Depende de (Core) | Responsabilidad |
|---|---|---|---:|---:|---|---|---|
| `bix_ui` | `lib` | — | 17 | 1 457 | *(ninguno)* | *(ninguno)* | Sistema visual, tema, formularios, tablas, `Status`, `Marks`, `icon_assets!`, archivos |
| `bix_app` | `lib` | — | 16 | 2 673 | `bix_ui` | `bix_core`, `bix_ia`, `bix_reports` | Base compartida de pantallas: `ProjectContext`, impresión, verificar, árbol, fecha, config, log, i18n, secrets, IA |
| `ui_cronograma` | `lib` | — | 15 | 3 817 | `bix_app`, `bix_ui` | `bix_core`, `bix_ia`, `bix_reports` | Pantalla de cronograma (`Schedule`): Gantt, tabla, valorizado, insumos, recursos, calendario, IA |
| `ui_presupuesto` | `lib` | — | 40 | 10 418 | `bix_app`, `ui_cronograma`, `bix_ui` | `bix_core`, `bix_ia`, `bix_reports` | Pantalla de presupuesto (`Budget`): hoja, ACUs, metrados, especificaciones, gastos generales, pie, fórmula, reportes, IA |
| `desktop` | `bin` | `desktop.exe` | 47 | 9 178 | `bix_app`, `ui_presupuesto`, `ui_cronograma`, `bix_ui` | `bix_core`, `bix_ia`, `bix_backup`, `bix_reports` | App principal: `main`, `inicio`, `conexion`, `proyecto`, `app_assets`, `locales/` |
| `bix_impresion` | `bin` | `bix_impresion.exe` | 3 | 1 118 | `bix_ui` | `bix_reports` | Estudio de impresión independiente (vista previa 1800px, caché LRU 3 págs., márgenes, fuentes, PDF, Excel, impresora) |
| `bix_conversiones` | `bin` | `bix_conversiones.exe` | 14 | 3 967 | `bix_ui` | `bix_backup`, `bix_calc` | Plugin independiente de importación/exportación Delphin ↔ BIX |

---

## 3. Jerarquía detallada de módulos por crate

### `ui/bix_ui` — Componentes visuales puros (sin `rust_i18n`, sin `bix_core`)
```text
ui/bix_ui/src/
├── lib.rs            helpers comunes (`on_enter`, `tip`)
├── estilo/           tema claro/oscuro, medidas, barra de título, toolbar, tablas, filas, scroll, sheet_style, menús
├── form.rs           card, heading, field, badge, section, search_box, pill, notice_banner
├── status.rs         Status { busy, message, error } y status_label
├── marks.rs          selección múltiple, arrastre y atajos de teclado sobre listas
├── assets.rs         macro `icon_assets!` y wrapper `WithKit`
└── files.rs          documents_folder (OneDrive), settings_folder, write_whole (atómico), read_capped, file_safe
```

### `ui/bix_app` — Base compartida por las pantallas de BIX
```text
ui/bix_app/src/
├── lib.rs            i18n!("../desktop/locales"), on_tokio, finish_before_exit, wait_on_exit, printed_levels, theme_switch, marks
├── proyecto.rs       ProjectContext (repository + credentials + runtime) y renewing/log_renewal
├── impresion/        PrintDialog, BuiltReport, PrintJob, deliver_in_background y lanzador de bix_impresion.exe
├── verificar.rs      «Verificar antes de imprimir» (`print_verified`, `remember`, `is_verified`)
├── arbol.rs          Tree de partidas (plegado y búsqueda por código/nombre/unidad)
├── fecha.rs          selector de fechas dd/mm/yyyy sobre `bix_core::cronograma::Date`
├── ia/               cliente compartido, `chat` (`Reply`, `Answer`, `settled`), `assistant_error`, `claude_code`, badge IA
├── config.rs         lectura/escritura de config.json (tema, idioma, impresión, estilo de hoja, IA)
├── errores.rs        SessionError, explain, rule_in_words, connection_in_words, notice_in_words
├── i18n.rs           Language (es/en), words() y test `every_text_exists_in_both_languages` (recorre los 4 crates UI)
├── log.rs            registro diario de errores y pánicos
└── secrets.rs        cifrado DPAPI de Windows para credenciales y API key de IA
```

### `ui/ui_cronograma` — Pantalla de Cronograma (`Schedule`)
> Regla estricta: **nunca** importa `ui_presupuesto` ni `desktop`.
```text
ui/ui_cronograma/src/
├── lib.rs            Schedule, ScheduleEvent, carga, replanificación, navegación de pestañas
├── tabla.rs          grilla editable de partidas, fechas, duraciones y predecesoras
├── gantt.rs          barras de Gantt, línea de tiempo, zoom, paneo y arrastre
├── flechas.rs        flechas de predecesoras entre barras
├── valorizado.rs     cronograma valorizado / desembolsos y curva S
├── insumos.rs        cronograma de adquisición de insumos
├── recursos.rs       histograma diario de personal y maquinaria
├── calendario.rs     días laborables y feriados
├── limites.rs        límites de recursos y parámetros
├── proyecto.rs       edición rápida de fechas y plazo del proyecto
├── ajustes.rs        menú de periodo y configuración
├── exportar.rs       exportación a MS Project XML y texto para IA
├── imprimir.rs       reportes del cronograma vía `bix_app::impresion`
├── verificar.rs      verificación del cronograma antes de imprimir
└── ia.rs             panel de asistente IA del cronograma
```

### `ui/ui_presupuesto` — Pantalla de Presupuesto (`Budget`)
> Depende de `bix_app` y `ui_cronograma` (`layout.rs` instancia `Schedule` y escucha `ScheduleEvent`).
```text
ui/ui_presupuesto/src/
├── lib.rs            Budget, BudgetEvent, FoldedNames, recarga y cola de cambios
├── layout.rs         navegación de páginas, barra superior, integración con Schedule, Render
├── editor.rs         edición en línea tipo hoja de cálculo
├── run.rs            ejecución en Tokio + parcheo incremental del snapshot
├── lookups.rs        búsquedas bajo demanda en catálogos
├── pick_items.rs     selección masiva de partidas para acciones por lote
├── widgets.rs        celdas, sugerencias y menús reutilizables
├── hoja/             hoja de partidas (`items/`, `actions.rs`, `clipboard.rs`, `keys.rs`, `menu.rs`)
├── detalle.rs        panel inferior/detalle de la partida seleccionada
├── acus/             análisis de costos unitarios (`mod.rs`, `actions.rs`, `add.rs`)
├── metrados/         hoja de metrados (`mod.rs`) y metrado de acero (`steel.rs`)
├── especificaciones/ especificaciones técnicas por partida
├── inputs.rs         página de insumos y precios del proyecto
├── subitems.rs       página de subpartidas
├── overheads.rs      página de gastos generales + plantillas
├── footer.rs         pie de presupuesto + plantillas
├── formula/          fórmula polinómica (`mod.rs`, `view.rs`)
├── reportes/         importación/exportación Excel/CSV, impresión y guía (`exchange.rs`, `import_guide.rs`, `examples.rs`)
├── review.rs         revisión del presupuesto antes de entregar/imprimir
├── ia/               panel flotante de asistentes IA (`mod.rs`, `view.rs`)
└── tests.rs + tests/ 22 tests UI headless (`#[gpui_kit::test]`) sobre BD temporal
```

### `ui/desktop` — Binario principal (`desktop.exe`)
```text
ui/desktop/
├── locales/          es.yml y en.yml únicos para los 4 crates UI
└── src/
    ├── main.rs       arranque, runtime Tokio (2–4 workers), ventana principal y wait_on_exit
    ├── comun/        app_assets.rs (iconos embebidos + test sobre los 4 crates UI) y re-export de `bix_app`
    ├── inicio/       Home, bienvenida, paleta de comandos, ajustes, apariencia, ajustes IA, actualizaciones
    ├── conexion/     ServerSession, hosting local de SurrealDB, credenciales recordadas, vistas de conexión/usuarios
    └── proyecto/     lista de proyectos, formulario, menú, apertura de Budget, catálogos, optimizar BD, plugins, `.bix`
```

### `ui/bix_impresion` — Estudio de Impresión (`bix_impresion.exe`)
```text
ui/bix_impresion/src/
├── main.rs           lee `--job <ruta>.bixprint`, borra el temporal, ventana de error visible si falla
├── studio.rs         motor de vista previa (Typst off-thread, caché LRU 3 págs.), impresión GDI por rangos, PDF y Excel
└── view.rs           barra superior, inspector de papel/márgenes/fuentes/tema/encabezado y escenario con zoom y scroll
```

### `ui/bix_conversiones` — Plugin Delphin ↔ BIX (`bix_conversiones.exe`)
```text
ui/bix_conversiones/src/
├── main.rs           arranque del plugin
├── delphin/          lectura/escritura Delphin, conversión `to_bix` / `from_bix` y verificación
├── costos.rs         adaptación a reglas puras de `bix_calc`
├── fechas.rs         adaptación de fechas a `bix_calc`
└── ui/               interfaz propia del plugin y protocolo `bix_backup::plugin`
```

---

## 4. Convenciones clave de la arquitectura UI

- **Textos (`rust-i18n`)**: existe una sola fuente de verdad en `ui/desktop/locales/{es,en}.yml`. `bix_app`, `ui_cronograma` y `ui_presupuesto` cargan `i18n!("../desktop/locales", fallback = "es")`. El test `bix_app::i18n::tests::every_text_exists_in_both_languages` verifica todas las claves usadas en los 4 crates.
- **Iconos embebidos**: `desktop` declara `ExtraIcons` en `app_assets.rs` y `every_icon_used_is_embedded` audita los 4 crates UI; `bix_impresion` y `bix_conversiones` embeben solo sus propios iconos.
- **Compilación y rendimiento**:
  - Tocar una vista en `ui_presupuesto` solo recompila `ui_presupuesto` + `desktop`, sin recompilar `bix_app` ni `ui_cronograma`.
  - Tocar `ui_cronograma` no recompila `bix_app`.
  - La feature `fast` (`gpui-kit/gpui-fast`) vive únicamente en `ui/desktop/Cargo.toml` (Cargo la unifica en el workspace).
  - En `release` (`lto = true`, `codegen-units = 1`, `opt-level = 3`), separar en crates tiene **cero costo en tiempo de ejecución**.
