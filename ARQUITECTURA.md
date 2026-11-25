# Arquitectura de BIX

BIX está dividido en dos mitades estrictas:

- **`core/`**: el motor. Aquí va todo el trabajo pesado: reglas de costos, base de datos, reportes, formato `.bix` y asistentes de IA. No conoce ninguna interfaz, no usa `gpui` y funciona en cualquier plataforma. Lo puede usar el escritorio de hoy o una web futura.
- **`ui/`**: lo que el usuario ve. Dibuja y conversa con el core, pero no calcula reglas propias.

El workspace es un solo `Cargo.toml` con perfil release `lto = true` y `codegen-units = 1`. Por eso separar en crates no cuesta nada en tiempo de ejecución: el binario final queda igual de rápido. A cambio, las compilaciones incrementales son más cortas y las dependencias quedan a la vista.

```
bix/
├── core/                 motor, sin UI
│   ├── bix_calc          reglas puras: números, fechas, costos
│   ├── bix_backup        formato .bix y tubería de plugins
│   ├── bix_reports       documentos → PDF / Excel / impresora
│   ├── bix_comun         base compartida: ids, errores, reglas, esquema
│   ├── bix_presupuesto   el presupuesto: partidas, ACUs, metrados, reportes
│   ├── bix_cronograma    el cronograma: CPM, valorizado, insumos, recursos
│   ├── bix_core          conexión, proyectos, .bix; re-exporta las tres
│   └── bix_ia            asistentes de IA
├── ui/                   interfaz
│   ├── bix_ui            componentes visuales compartidos
│   ├── bix_app           base compartida de pantallas (contexto, impresión, IA, i18n, config)
│   ├── ui_cronograma     pantalla de cronograma (Gantt, valorizado, insumos, recursos, calendario)
│   ├── ui_presupuesto    pantalla de presupuesto (hoja, ACUs, metrados, fórmulas, reportes)
│   ├── desktop           la app de escritorio (binario `desktop`: inicio, conexión, proyectos)
│   ├── bix_impresion     estudio de impresión independiente (binario `bix_impresion`)
│   └── bix_conversiones  plugin Delphin ↔ BIX
├── ejemplos/             datos de ejemplo usados por tests
└── ARQUITECTURA.md       este documento
```

## Dependencias

Las flechas indican «usa a». Ninguna crate del core apunta a `ui/`.

```
    desktop ──→ ui_presupuesto ──→ ui_cronograma ──→ bix_app
       │              │                  │              │
       │              └──────────────────┴──────────────┼──→ bix_ui
       │                                                ├──→ bix_ia ──→ bix_core ──→ bix_calc
       └──→ bix_backup                                  └──→ bix_reports   │   └──→ bix_reports
                                                                           └──→ bix_backup

    bix_impresion    → bix_reports, bix_ui
    bix_conversiones → bix_backup, bix_calc, bix_ui
```

| Crate | Líneas | Depende de | Para qué |
|---|---:|---|---|
| `bix_calc` | ~630 | nada | Reglas que deben dar el mismo resultado en todas partes |
| `bix_backup` | ~640 | serde | Leer y escribir `.bix`; hablar con plugins |
| `bix_reports` | ~2 200 | typst, rust_xlsxwriter | Convertir un `Document` en PDF, Excel o impresión |
| `bix_comun` | ~1 000 | surrealdb | Ids, errores, reglas, esquema de la BD, texto, verificado |
| `bix_presupuesto` | ~8 500 | comun, calc, reports, surrealdb | El presupuesto y su persistencia |
| `bix_cronograma` | ~3 700 | comun, presupuesto, calc, reports | El cronograma y su persistencia (`ScheduleStore`) |
| `bix_core` | ~6 500 | comun, presupuesto, cronograma, backup, surrealdb | Conexión, proyectos y `.bix`; fachada con `comun`, `presupuesto`, `cronograma` |
| `bix_ia` | ~3 000 | bix_core, reqwest | Asistentes de presupuesto y cronograma |
| `bix_ui` | ~1 500 | gpui-kit | Estilo, formularios, tablas, estado de pantalla |
| `bix_app` | ~2 500 | bix_core, bix_ia, bix_ui, bix_reports | Contexto de proyecto, impresión, verificar, árbol, fecha, config, log, i18n, secrets y chat IA |
| `ui_cronograma` | ~4 300 | bix_app | Pantalla de cronograma (`Schedule`: Gantt, valorizado, insumos, recursos, calendario, IA) |
| `ui_presupuesto` | ~11 500 | bix_app, ui_cronograma | Pantalla de presupuesto (`Budget`: hoja, ACUs, metrados, gastos generales, fórmula, reportes, IA) |
| `desktop` | ~9 000 | bix_app, ui_presupuesto, ui_cronograma, bix_backup | Binario principal: `main`, `inicio`, `conexion`, `proyecto`, `app_assets` y `locales/` |
| `bix_impresion` | ~1 000 | bix_reports, bix_ui | Estudio de impresión independiente (`bix_impresion.exe`) |
| `bix_conversiones` | ~4 300 | backup, calc, ui | Convertir proyectos Delphin a `.bix` y de vuelta |

### ¿Por qué `bix_calc` es una crate aparte si es pequeña?

Por tamaño no lo justificaría. Lo que la justifica es que la usan dos programas: `bix_core` y `bix_conversiones`. Conversiones no puede depender de `bix_core` sin arrastrar SurrealDB entero. Antes tenía sus propias copias de las reglas y ya se habían desviado: 1.005 redondeaba a 1.00 en vez de 1.01, y la merma no se redondeaba. Ahora la regla existe una sola vez.

Con `bix_plugin` pasaba lo contrario: era pequeña y nadie la necesitaba sola. Por eso se fundió dentro de `bix_backup::plugin`.

---

## Core

### `bix_calc`: reglas puras
No tiene dependencias, no hace IO y no reserva memoria salvo en textos.

| Módulo | Contenido |
|---|---|
| `numero` | `rounded` (redondeo como Excel, 1.005 → 1.01), `money`, `up_to` |
| `calendario` | `Date`: aritmética civil, días ↔ fecha, día de la semana. `Calendar`: días laborables y feriados de Perú |
| `costo` | `%mo`, cuadrilla, merma, parcial de metrado y kilos de acero, todo con su redondeo |

### `bix_backup`: archivos y plugins
| Módulo | Contenido |
|---|---|
| `bix_files` | Modelo, formato y verificación del archivo `.bix` (también lee el formato antiguo) |
| `plugin` | Tubería BIX ↔ plugin: `Task`, `Tag`, lectura y escritura por stdin/stdout. Solo usa std |

### `bix_reports`: documentos
Recibe un `Document` abstracto y lo entrega. No conoce presupuestos ni cronogramas, y todos los textos le llegan ya traducidos (`labels`).

| Módulo | Contenido |
|---|---|
| `document` | `Document`, tablas, filas y niveles: lo que se va a imprimir |
| `page` | Tamaño, márgenes y orientación |
| `pdf` | Render con Typst |
| `excel` | Hojas Excel, curvas S |
| `printer` | Impresión directa en Windows (feature `printer`) |

### `bix_core` y sus crates: dominio y base de datos
`comun`, `presupuesto` y `cronograma` son crates propias (`bix_comun`, `bix_presupuesto`, `bix_cronograma`): cada una compila aparte y un cambio en el cronograma no recompila el presupuesto. `bix_core` las re-exporta con su nombre de módulo, así que `bix_core::presupuesto::…` sigue valiendo. Como `BudgetRepository` es de `bix_presupuesto`, lo que el cronograma guarda es el trait `cronograma::ScheduleStore` (despacho estático, sin cajas): quien llame `repository.save_task(..)` importa el trait.

Cada módulo de dominio sigue la misma forma: modelo, reglas puras, consultas `.surql` en `queries/` y un repositorio. Las reglas se prueban sin BD.

| Módulo | Contenido |
|---|---|
| `comun` | Base compartida: `RecordId`/claves (`id`), errores de dominio (`error`, `domain_error`, `rule`), esquema de la BD (`schema` + `.surql`), `texto` (búsqueda sin acentos, `split_line`, `parse_number`), `verificado`, `query_lint` |
| `conexion` | Abrir la BD embebida o un servidor, CRUD de proyectos, claves de acceso, selección |
| `proyecto` | Lista de proyectos, datos del proyecto y catálogos (insumos, índices, unidades) |
| `presupuesto` | El corazón: partidas, ACUs (`costs`), metrados, gastos generales (`overhead`), fórmula polinómica (`formula`), cambios validados (`change`), reportes (`reportes`), revisión antes de imprimir (`review`, `verificado`), formato de números (`format`, sobre `bix_calc`) |
| `cronograma` | Tareas, dependencias, ruta crítica, plazo, calendario, recursos, insumos, valorizado, verificación, exportación a MS Project |
| `transferencia` | Exportar e importar el proyecto completo entre `.bix` y la BD |

Las dependencias internas van en una sola dirección:

```
bix_comun ← bix_presupuesto ← bix_cronograma      (crates)
     ↑             ↑                ↑
     └──── bix_core: conexion, proyecto, transferencia
```

### `bix_ia`: asistentes
Contexto, prompts, memoria y propuestas de los asistentes. Usa `bix_core` solo por su API pública (`BudgetRepository::connection()`).

| Módulo | Contenido |
|---|---|
| `profile`, `assistants/` | Perfiles de asistente (YAML) y sus prompts |
| `context` | Lo que el asistente ve del presupuesto |
| `budget`, `item`, `acu`, `inputs`, `measurements`, `specs` | Propuestas por área del presupuesto (`Proposal`) |
| `cronograma` | Asistente del cronograma (`ScheduleProposal`) |
| `memory` | Historial de conversaciones en la BD (`Outcome`) |

---

## UI

### `bix_ui`: componentes compartidos
Se usa en el escritorio y en Conversiones. No tiene `rust_i18n`: recibe los textos ya traducidos.

| Módulo | Contenido |
|---|---|
| `estilo` | Tema, medidas, barra de título, toolbar, tablas, filas, scroll, `sheet_style`, `menu` (`entry`/`entry_keys`: menús sobre una entidad débil) |
| `form` | `card`, `heading`, `field`, `badge`, `section`, `search_box`, `pill` |
| `status` | `Status { busy, message, error }` con `begin`/`done`/`fail`/`say`/`say_error`/`show`/`clear` |
| `marks` | Marcas visuales (verificado, pendiente…) |
| `assets` | Macro `icon_assets!`: cada app declara sus iconos |
| `files` | `documents_folder` (sigue a OneDrive), `write_whole` (escritura atómica), `read_capped`, `file_safe` |

### `bix_app`: base compartida de pantallas
Lo que comparten `desktop`, `ui_presupuesto` y `ui_cronograma`, sin dependencias circulares. Apunta a `../desktop/locales` con `rust_i18n`.

| Módulo | Contenido |
|---|---|
| `proyecto` | `ProjectContext` (repositorio, credenciales y runtime) y `renewing` |
| `impresion` | Diálogo de impresión, entrega en segundo plano (`deliver_in_background`) y lanzador de `bix_impresion.exe` |
| `verificar` | «Verificar antes de imprimir» (`print_verified`, `remember`, `is_verified`) |
| `arbol` | Árbol de partidas (`Tree`, plegado y búsqueda) |
| `fecha` | Selector de fecha (`date_state`, `show`, `picked`) |
| `ia` | Lo común a ambos asistentes: cliente, `assistant_error`, `claude_code`, insignia `IA`, perfiles y `chat` (`Reply`, `arrived`, `settled`) |
| `config`, `errores`, `i18n`, `log`, `secrets` | Ajustes guardados, errores en palabras, idioma, log de errores y bóveda DPAPI |

### `ui_cronograma`: pantalla de cronograma
Depende de `bix_app` (nunca de `ui_presupuesto` ni de `desktop`).

| Módulo | Contenido |
|---|---|
| `lib.rs` | `Schedule`, `ScheduleEvent`, carga, replanificación y navegación de pestañas |
| `tabla`, `gantt`, `flechas` | Grilla editable, barras de Gantt, zoom/arrastre y flechas de predecesoras |
| `valorizado`, `insumos`, `recursos`, `calendario`, `limites`, `proyecto` | Vistas del cronograma y edición de fechas/plazo |
| `ajustes`, `exportar`, `imprimir`, `verificar`, `ia` | Configuración, exportación MS Project, reportes, verificación y panel de IA |

### `ui_presupuesto`: pantalla de presupuesto
Depende de `bix_app` y `ui_cronograma` (`layout.rs` crea `Schedule` y escucha `ScheduleEvent`).

| Módulo | Contenido |
|---|---|
| `lib.rs`, `layout`, `editor`, `run`, `lookups`, `pick_items`, `widgets` | `Budget`, `BudgetEvent`, navegación, edición en línea y ejecución de cambios |
| `hoja` | Hoja de partidas, portapapeles, teclado y menús |
| `detalle`, `acus`, `metrados`, `especificaciones` | Detalle de la partida seleccionada (ACU, metrados/acero, especificaciones) |
| `inputs`, `subitems`, `overheads`, `footer`, `formula` | Páginas del presupuesto (insumos, subpartidas, gastos generales, pie y fórmula polinómica) |
| `reportes`, `review`, `ia`, `tests` | Importación/exportación/impresión, revisión, panel de IA y tests UI headless |

### `desktop`: la app
Arma la ventana principal y las pantallas de entrada sobre `bix_app`, `ui_presupuesto` y `ui_cronograma`.

| Módulo | Contenido |
|---|---|
| `main.rs` | Arranque, runtime de Tokio y ventana principal |
| `comun` | `app_assets` (iconos embebidos + test sobre los 4 crates UI) y re-export de `bix_app` |
| `conexion` | Conectarse a la BD local o a un servidor: `server`, `hosting`, `vista`, `remembered` |
| `inicio` | `Home`: la ventana principal, bienvenida, paleta de comandos, ajustes, apariencia, ajustes de IA y actualizaciones |
| `proyecto` | Lista de proyectos, formulario, menú del proyecto, catálogos, optimizar BD, plugins, archivo del proyecto |
| `locales/` | `es.yml` y `en.yml` únicos (compartidos por `bix_app`, `ui_cronograma`, `ui_presupuesto` y `desktop`) |

### `bix_conversiones`: plugin Delphin
| Módulo | Contenido |
|---|---|
| `delphin` | Leer Delphin, convertir en ambos sentidos (`to_bix`, `from_bix`) y verificar |
| `costos`, `fechas` | Adaptan Delphin a las reglas de `bix_calc`. No tienen reglas propias |
| `ui` | Ventana del plugin y comunicación con BIX (`bix_backup::plugin`) |

---

## Componentes reutilizados

Cada patrón que se repetía ahora vive en un solo lugar:

| Componente | Dónde | Reemplaza |
|---|---|---|
| Reglas de redondeo, fechas y costos | `bix_calc` | Copias en Conversiones, log, proyecto y metrados |
| `ProjectContext` + `renewing` | `bix_app/src/proyecto.rs` | `repository` + `credentials` + `runtime` repetidos en `Budget` y `Schedule`, y ~15 bloques de renovación de sesión |
| `ServerSession::call` | `desktop/src/conexion/server.rs` | ~10 `renewing(.. map_err(SessionError::from))` |
| `Status` | `bix_ui::status` | Tríos `busy`/`message`/`error` en `Home`, `Budget` y `Schedule` |
| `deliver_in_background` | `bix_app/src/impresion` | Flujo de impresión copiado en presupuesto y cronograma |
| `print_verified` | `bix_app/src/verificar.rs` | «Verificar antes de imprimir» copiado en dos sitios |
| `ia::chat` (`Reply`, `arrived`, `settled`) | `bix_app/src/ia/chat.rs` | Los dos paneles de IA casi idénticos |
| `entry` / `entry_keys` | `bix_ui::estilo::menu` | Tres copias de menús contextuales |
| `form::*` | `bix_ui::form` | Helpers de página repartidos en inicio, límites y lista de proyectos |
| `labels` en `Document` | `bix_reports` | Textos en español fijos en el código |

## Reglas para crecer

1. **¿Va en el core o en la UI?** Si calcula, guarda, valida o genera un archivo, va en el core. Si dibuja o reacciona a un clic, va en la UI. El core nunca importa `gpui` ni `rust_i18n`: los textos le llegan por parámetro (`Words`, `labels`).
2. **¿Módulo o crate nueva?** Por defecto, un módulo dentro de la crate que corresponda. Una crate nueva solo se justifica si otro programa la necesita sin arrastrar lo demás (como `bix_calc`) o si es un bloque grande y aislado con dependencias propias (como `bix_ia` con `reqwest`).
3. **Nombres**: los módulos de dominio van en español (`presupuesto`, `cronograma`, `proyecto`) y el código y la documentación en inglés. Las crates usan el prefijo `bix_`.
4. **Sin ciclos**: dentro de cada crate los módulos dependen en una sola dirección. Si dos módulos se necesitan entre sí, lo común baja a `comun`.
5. **Sin duplicar**: antes de escribir un helper, busca en `bix_calc`, `bix_core::comun`, `bix_ui` y `desktop::comun`.
6. **Rendimiento**: nada que gaste CPU o RAM sin una razón clara. Las consultas pesadas se ejecutan en Tokio (`on_tokio`) y nunca en el hilo de la UI.
7. **Base de datos**: no hay migraciones. El esquema vive en `core/bix_comun/src/schema/*.surql`.
8. **Versión**: `workspace.package.version` (formato `2026.0.x`) sube con cada cambio.

## Compilar

```powershell
cargo fmt --all
```
```powershell
cargo clippy --workspace --all-targets
```
```powershell
cargo test --workspace
```
Release normal:
```powershell
cargo build --release
```
Release rápida:
```powershell
cargo build --release --features fast --target-dir target/fast
```
