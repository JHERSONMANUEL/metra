# El core de Metra

Todo el trabajo de Metra sin interfaz: reglas, cálculo, base de datos, reportes y archivos `.metra`.
Ninguna crate de `core/` depende de `ui/`. Cada crate compila por separado, así que un cambio en
el cronograma no recompila el presupuesto. Con LTO y `codegen-units=1`, esa separación no cuesta
nada en el ejecutable final.

> Versión del workspace: `2026.0.14`.

## Carpetas

```
core/
├── comun/
│   ├── metra_calc            reglas puras: redondeo, fechas, calendario, costo de una fila (0 deps)
│   ├── metra_backup          formato .metra y tubería de plugins
│   ├── metra_documento       Document y Sheet como datos puros (sin Typst ni Excel)
│   ├── metra_comun           ids internos (RwLock), errores, reglas, esquema SurrealDB, texto, verificado
│   ├── metra_datos           modelo compartido del presupuesto, costos, IndexedSnapshot, repositorio solo-lectura
│   ├── metra_conexion        conexión SurrealKV/WebSocket, sesiones, autenticación, namespaces y proyectos
│   └── metra_ia              asistentes de IA (Claude) del presupuesto y del cronograma
├── metra/
│   ├── metra_presupuesto     partidas, ACUs, metrados, GG, pie, fórmula, reportes, importación CSV/Excel
│   └── metra_transferencia   exportación e importación de archivos .metra (presupuesto + cronograma)
├── cronograma/
│   └── metra_cronograma      CPM sobre CSR, plazo, recursos, insumos, valorizado, MS Project (feature `ia` opcional)
├── impresion/
│   └── metra_impresion_core  Typst PDF/raster, Excel (.xlsx) e impresión Windows GDI (features `pdf`, `excel`, `printer`)
└── conversiones/
    └── metra_delphin         motor de conversión Delphin Express (SQLite y MS-NRBF .dprj) sin UI
```

## Jerarquía de dependencias

Las flechas significan «usa a». Nada apunta hacia arriba, y no hay ciclos.

```mermaid
graph TD
    ia[metra_ia] --> core[metra_core]
    core --> crono[metra_cronograma]
    core --> pres[metra_presupuesto]
    core --> comun[metra_comun]
    core --> backup[metra_backup]
    core --> reports[metra_reports]
    crono --> pres
    crono --> comun
    crono --> calc[metra_calc]
    crono --> reports
    pres --> comun
    pres --> calc
    pres --> reports
    comun --> calc
```

Por capas, de la base a la cima:

| Capa | Crates | Qué sabe |
|---|---|---|
| 0 · puras | `metra_calc`, `metra_backup`, `metra_reports` | Nada de BD ni de dominio de proyectos. `metra_calc` no tiene dependencias. |
| 1 · base | `metra_comun` | Ids, errores y el esquema de SurrealDB |
| 2 · dominio | `metra_presupuesto` → `metra_cronograma` | El presupuesto, y el cronograma encima de él |
| 3 · fachada | `metra_core` | Abrir la BD, proyectos, `.metra` |
| 4 · asistentes | `metra_ia` | Usa solo la API pública de `metra_core` |

Dependencias externas principales:

| Crate | Externas |
|---|---|
| `metra_calc` | ninguna |
| `metra_backup` | serde, serde_json, zstd |
| `metra_reports` | typst (+layout, pdf, render), rust_xlsxwriter, windows (feature `printer`) |
| `metra_comun` | surrealdb, surrealdb-types, thiserror, rustc-hash, hashbrown |
| `metra_presupuesto` | surrealdb, rustc-hash, hashbrown (`inline-more`), calamine |
| `metra_cronograma` | surrealdb, rustc-hash |
| `metra_core` | surrealdb (`kv-surrealkv`, `protocol-ws`, `allocator`), tokio, serde, serde_json, thiserror |
| `metra_ia` | reqwest (`json`, `rustls`), serde_norway (YAML), serde |

Solo `metra_core` elige el motor de SurrealDB (SurrealKV local y WebSocket). El resto usa sus
tipos.

## Ejecutables que usan el core

En `core/` no hay ejecutables; todos están en `ui/`.

| Binario | Crate | Usa del core |
|---|---|---|
| `desktop` (la app Metra) | `ui/desktop` (+ `metra_app`, `ui_presupuesto`, `ui_cronograma`) | `metra_core`, `metra_ia`, `metra_reports`, `metra_backup` |
| `metra_conversiones` (plugin Delphin ↔ Metra) | `ui/metra_conversiones` | `metra_backup`, `metra_calc` (sin SurrealDB) |
| `metra_impresion` | `ui/metra_impresion` | `metra_reports` |

Por eso existe `metra_calc`: Conversiones aplica las mismas reglas de redondeo, fechas y costos
que el core sin arrastrar la base de datos.

---

## Módulos por crate

### `metra_calc`: reglas puras
| Módulo | Contenido |
|---|---|
| `numero` | Cómo se redondean y escriben las cifras (`rounded`, `money`), con el ajuste tipo Excel (1.005 → 1.01) |
| `calendario` | `Date` (días desde 1970), `Calendar` (días laborables y feriados), `peru_holidays`, error `NoWorkdays` |
| `costo` | Costo de una fila: `%mo`, cuadrilla, merma, parcial de metrado, kilos de acero |

### `metra_backup`: archivos `.metra`
| Módulo | Contenido |
|---|---|
| `metra_files::model` | Lo que guarda un `.metra` (`ProjectFile`, `ItemInfo`, `LinkInfo`…), sin ids |
| `metra_files::format` | Bytes: magia + JSON comprimido con zstd |
| `metra_files::check` | Que todo lo nombrado exista en el archivo |
| `metra_files::error` | `FileError` como dato |
| `plugin` | Tubería Metra ↔ plugins (solo std) |

### `metra_reports`: documentos
| Módulo | Contenido |
|---|---|
| `document` | `Document`: encabezado, tablas, textos, `labels` traducidos |
| `page` | `PageSetup`: papel, márgenes, orientación |
| `pdf` | Maquetado con Typst (`document.typ`) |
| `excel` | `Sheet` (tablas de datos), CSV y XLSX, documentos a Excel |
| `printer` | Impresión directa en Windows (feature `printer`) |

### `metra_comun`: lo compartido
| Módulo | Contenido |
|---|---|
| `id` | `RecordId` interno: cada id existe una vez durante toda la ejecución |
| `error` | `DbError` y cómo se leen los errores de SurrealDB (`Said`) |
| `rule` | `Rule`: todas las reglas como dato (`rule:<clave>` en los `THROW`) |
| `domain_error` | `DomainError` de los datos del proyecto |
| `schema` + `schema/*.surql` | Esquema de la BD: tablas, jerarquía, catálogo, únicos |
| `texto` | Búsqueda sin acentos (`fold`, `Query`, `top`), `split_line`, `parse_number` |
| `verificado` | Huella de «verificar antes de imprimir» |
| `query_lint` (test) | Guarda contra `WHERE` sin índice en bucles; revisa los `.surql` de todo `core/` |
| `Words`, `keys`, `test_path` | Textos que da la app; ayudas de test (feature `test-support`) |

### `metra_presupuesto`: el presupuesto
Su centro es `BudgetRepository`: abre un proyecto, lo lee (`load`) y aplica `BudgetChange`.
Cada cambio es una transacción con la recarga en la misma petición.

| Módulo | Contenido |
|---|---|
| `model` | Datos y reglas puras: partidas, títulos, códigos, insumos, ACUs |
| `indexed` | `IndexedSnapshot`: el snapshot con sus búsquedas, armado una vez |
| `amount` | `Amount`: número del presupuesto leído una vez |
| `costs` | La pasada de costos (usa `metra_calc::costo`) |
| `expr` | Evaluador de fórmulas sin asignaciones (metrados, pie) |
| `format` | Códigos `01.02` → `1.2` y montos (sobre `metra_calc`) |
| `change/` | `BudgetChange`, su validación (`validate`) y su consulta (`prepare`) |
| `reload` | Releer solo hasta donde llega el cambio |
| `queries/*.surql` | Las 52 consultas de escritura |
| `metrados/` | `measurement` (por filas) y `steel` (acero en kilos, catálogo de barras) |
| `overhead` | Gastos generales |
| `footer` | Pie de presupuesto |
| `formula/` | Fórmula polinómica: `polynomial` (cálculo), `indices` (INEI desde archivo), `store` |
| `reportes/` | Presupuesto, ACUs, insumos, GG, fórmula, metrados; CSV/Excel (`sheet`, `table`, `import`) |
| `review` | «Verificar» del presupuesto |
| `verificado` | Guarda la huella de la última verificación limpia |
| `search` | Autocompletado sobre el catálogo |

### `metra_cronograma`: el cronograma
Fechas y duraciones nunca se guardan: siguen al presupuesto. Solo se guarda lo que fija el
usuario.

| Módulo | Contenido |
|---|---|
| `calendario` | Re-exporta `metra_calc::calendario` |
| `tareas` | `TaskSettings` de cada partida y la duración que da (metrado ÷ rendimiento) |
| `dependencias` | Predecesoras (`1.2FC+2`, `+7dc` en días calendario), chequeo de ciclos |
| `ruta_critica` | CPM sobre CSR: holguras, partidas críticas, `Plan`, `candidate_paths` (rutas posibles) |
| `plazo` | Ajustar al plazo acortando la ruta crítica |
| `recursos` | Obreros y máquinas por día, límites diarios |
| `insumos` | Adquisición de insumos por período |
| `valorizado` | Montos por período, curva S, avance real |
| `verificacion` | «Verificar» del cronograma |
| `reportes` | PDF/Excel del cronograma |
| `msproject` | Exportar a MS Project (MSPDI XML) |
| `modelo` | `ScheduleData`: lo guardado, tal como lo lee el resto |
| `store` + `queries/` | **`ScheduleStore`**: trait sobre `BudgetRepository` (`schedule_data`, `save_task`, `save_calendar`…) |

`ScheduleStore` es un trait porque `BudgetRepository` pertenece a otra crate (regla de
huérfanos). El despacho es estático, sin `dyn` ni cajas. Quien llame
`repository.save_task(..)` importa `metra_core::cronograma::ScheduleStore`.

### `metra_core`: conexión, proyectos y fachada
| Módulo | Contenido |
|---|---|
| `conexion` | Abrir el espacio local (SurrealKV) o un servidor (WebSocket) |
| `conexion::server` | `Session`: `connect`, `navigation` (namespaces/BD), `access` (roles), `users`, `renewal` (volver a iniciar sesión), `projects`, `budget`, `transfer` |
| `conexion::{crud, access_key, selection, error, embedded}` | CRUD de proyectos, claves de acceso Metra, selección, errores de conexión |
| `proyecto` | `Project` y su `store` (crear, leer, renombrar, borrar, paginar) |
| `proyecto::catalogs` | Catálogos de la BD: `change`, `replace` («Reemplazar»), `similar` (Optimizar BD) |
| `transferencia` | `.metra` ↔ BD: `export_project`, `encode`, `decode`, `import_project` (todo o nada) |
| `comun`, `presupuesto`, `cronograma` | **Re-exportes** de `metra_comun`, `metra_presupuesto`, `metra_cronograma` |

Por los re-exportes, `metra_core::presupuesto::BudgetRepository` y `metra_core::cronograma::Plan`
siguen funcionando igual que antes de separar.

Los tests de integración contra la BD viven en `conexion/server/tests/` (`budget`,
`catalog`, `projects`, `reload`, `remove`, `scale`, `schedule`, `steel`, `ten_thousand`,
`transfer`).

### `metra_ia`: asistentes
| Módulo | Contenido |
|---|---|
| `lib` | Cliente de la API Messages de Claude (HTTP directo), propuestas (`Proposal`) |
| `profile` + `assistants/` | Cada asistente descrito en YAML |
| `context`, `item` | Lo que el asistente ve del presupuesto o de una partida |
| `budget`, `item`, `acu`, `inputs`, `measurements`, `specs` | Asistentes por área del presupuesto |
| `cronograma` | Asistente del cronograma (`ScheduleProposal`) |
| `memory` + `queries/` | Memoria de conversaciones por proyecto |

---

## Convenciones

- **Consultas**: el SurrealQL va en `queries/*.surql` junto al módulo y entra con
  `include_str!`. `query_lint` revisa todas las de `core/`.
- **Sin migraciones**: el esquema está en `metra_comun/src/schema/*.surql`. Un campo nuevo se
  agrega con `DEFINE FIELD IF NOT EXISTS`.
- **Idioma**: el core no tiene textos. Devuelve `Rule` y `DomainError` como datos y recibe
  `Words` para los reportes. La UI traduce.
- **Visibilidad**: `pub` solo lo que usa otra crate. Lo interno queda `pub(crate)` o `pub(super)`.
- **Tests de otras crates**: feature `test-support` (en `metra_comun`, reenviada por `metra_core`)
  para `test_path` y `keys`.
- **Rendimiento**: ids internos, índices `hashbrown` sin copiar ids, CPM sobre arrays planos
  (CSR) con scratch reutilizable, recarga parcial tras cada cambio.

## Compilar una sola crate

```powershell
cargo clippy -p metra_cronograma --all-targets
```

```powershell
cargo test -p metra_presupuesto
```
