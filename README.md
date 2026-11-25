<div align="center">

# BIX

**Presupuestos y cronogramas de obra, rápidos, nativos y sin depender de la nube.**

![Versión](https://img.shields.io/badge/versión-2026.0.13-2563eb)
![Rust](https://img.shields.io/badge/Rust-1.100%2B%20·%20edición%202024-b7410e)
![Plataforma](https://img.shields.io/badge/plataforma-Windows-0078d4)
![Base de datos](https://img.shields.io/badge/BD-SurrealDB%204-ff00a0)
![UI](https://img.shields.io/badge/UI-GPUI%20Kit-111827)

</div>

---

BIX es una aplicación de escritorio para elaborar **presupuestos de obra** (partidas, análisis de costos unitarios, metrados, gastos generales y fórmula polinómica) y sus **cronogramas** (Gantt, ruta crítica, valorizado, curva S, adquisiciones y recursos). Está escrita en Rust y su interfaz es nativa, con aceleración por GPU. Trabaja con una base de datos local embebida o contra un servidor compartido.

Sus prioridades son el **rendimiento** (poca CPU y poca RAM, también en presupuestos de miles de partidas), la **exactitud** (los montos redondean como se imprimen) y que **la lógica no dependa de la interfaz**.

## Contenido

- [Funcionalidades](#funcionalidades)
- [Arquitectura](#arquitectura)
- [Estructura del repositorio](#estructura-del-repositorio)
- [Requisitos](#requisitos)
- [Compilar y ejecutar](#compilar-y-ejecutar)
- [Pruebas y calidad](#pruebas-y-calidad)
- [Rendimiento](#rendimiento)
- [Datos y formato `.bix`](#datos-y-formato-bix)
- [Idiomas](#idiomas)
- [Convenciones](#convenciones)
- [Versionado](#versionado)
- [Documentación](#documentación)

## Funcionalidades

### Presupuesto
- **Hoja de partidas** jerárquica con títulos, partidas y subpartidas, y edición en línea con portapapeles y teclado.
- **Análisis de costos unitarios (ACU)**: mano de obra, materiales, equipos y subcontratos. Incluye cuadrilla, rendimiento, `%mo` y subpartidas anidadas.
- **Metrados**: por dimensiones (largo × ancho × alto × veces) y de **acero** (kilos por diámetro), cada uno con su redondeo.
- **Insumos del proyecto** con búsqueda sin acentos ni mayúsculas, detección de duplicados y unificación.
- **Gastos generales y pie del presupuesto**: costo directo, gastos generales, utilidad, IGV y fórmulas entre filas con alias.
- **Fórmula polinómica** con índices unificados.
- **Especificaciones técnicas** por partida.
- **Reportes** a PDF, Excel o impresora: presupuesto, ACUs, insumos, metrados y fórmula polinómica.
- **Importación** desde Excel y CSV (ver [`ejemplos/FORMATO_CSV.md`](ejemplos/FORMATO_CSV.md)).
- **Verificar antes de imprimir**: la revisión detecta incoherencias y recuerda lo ya verificado.

### Cronograma
- **Gantt** interactivo con zoom, arrastre y flechas de predecesoras (FC, CC, FF y CF, con desfase en días laborables o calendario).
- **Ruta crítica (CPM)** con holguras y enlaces determinantes.
- **Ajustar al plazo**: acorta o alarga las partidas críticas hasta cumplir el plazo contractual, sin pasarse.
- **Calendario laboral** con semana configurable y feriados de Perú.
- **Cronograma valorizado** por mes o semana, con avance programado contra avance real y **curva S**.
- **Cronograma de adquisiciones**: insumos por periodo, con días de anticipación.
- **Recursos**: picos diarios, límites por insumo y duraciones según cuadrillas.
- **Exportación a MS Project** y reportes del cronograma.

### Asistentes de IA
- Asistentes para el presupuesto (partidas, ACUs, insumos, metrados y especificaciones) y para el cronograma.
- Funcionan con **propuestas**: el asistente sugiere y el usuario aplica o descarta. Nada se escribe sin confirmación.
- Guardan memoria de cada conversación en la base de datos del proyecto.

### Conexión y colaboración
- **Base local embebida** (SurrealKV), sin instalar nada.
- **Servidor SurrealDB** por WebSocket, con usuarios, roles y miembros por proyecto.
- Claves guardadas con **DPAPI** de Windows.

### Herramientas incluidas
| Ejecutable | Para qué sirve |
|---|---|
| `desktop` | La aplicación principal |
| `bix_impresion` | Estudio de impresión independiente |
| `bix_conversiones` | Plugin para convertir proyectos **Delphin ↔ BIX** |

## Arquitectura

BIX se divide en dos mitades estrictas:

| Mitad | Responsabilidad | Regla |
|---|---|---|
| **`core/`** | Reglas de costos, base de datos, cronograma, reportes, formato `.bix` y asistentes de IA | No conoce ninguna interfaz: no usa `gpui` ni `rust_i18n`, y los textos le llegan por parámetro |
| **`ui/`** | Lo que el usuario ve: ventanas, tablas, diálogos | Dibuja y le pregunta al core. No tiene reglas de negocio propias |

```mermaid
flowchart TD
    subgraph UI["ui/"]
        desktop --> ui_presupuesto --> ui_cronograma --> bix_app
        bix_app --> bix_ui
        bix_impresion --> bix_ui
        bix_conversiones --> bix_ui
    end
    subgraph CORE["core/"]
        bix_ia --> bix_core
        bix_core --> bix_cronograma --> bix_presupuesto --> bix_comun --> bix_calc
        bix_core --> bix_backup
        bix_presupuesto --> bix_reports
    end
    bix_app --> bix_ia
    bix_app --> bix_reports
    bix_impresion --> bix_reports
    bix_conversiones --> bix_backup
    bix_conversiones --> bix_calc
```

Las dependencias van siempre de arriba hacia abajo. Ninguna crate del core apunta a `ui/` y no hay ciclos. El release se compila con LTO y `codegen-units = 1`, así que dividir el código en crates no cuesta nada en tiempo de ejecución. A cambio, las compilaciones incrementales son más cortas y las dependencias quedan a la vista.

## Estructura del repositorio

```
bix/
├── core/                    motor, sin UI
│   ├── bix_calc             reglas puras: redondeo, fechas, calendario, costos
│   ├── bix_backup           formato .bix y tubería de plugins
│   ├── bix_reports          Document → PDF (Typst) / Excel / impresora
│   ├── bix_comun            ids, errores, reglas de dominio, esquema de la BD, texto
│   ├── bix_presupuesto      partidas, ACUs, metrados, gastos generales, fórmula, reportes
│   ├── bix_cronograma       CPM, plazo, valorizado, insumos, recursos, MS Project
│   ├── bix_core             conexión, proyectos, transferencia; fachada de las tres anteriores
│   └── bix_ia               asistentes de IA
├── ui/                      interfaz (GPUI Kit)
│   ├── bix_ui               componentes visuales compartidos
│   ├── bix_app              base de pantallas: contexto, impresión, verificar, IA, config, i18n
│   ├── ui_presupuesto       pantalla de presupuesto
│   ├── ui_cronograma        pantalla de cronograma
│   ├── desktop              binario principal: inicio, conexión, proyectos, locales/
│   ├── bix_impresion        estudio de impresión
│   └── bix_conversiones     plugin Delphin ↔ BIX
├── ejemplos/                datos de ejemplo usados por los tests
├── ARQUITECTURA.md          arquitectura detallada
└── Cargo.toml               workspace, dependencias, lints y perfiles
```

## Requisitos

- **Rust 1.100 o superior** (edición 2024). Se instala con [rustup](https://rustup.rs).
- **Windows 10/11**: la impresión directa, DPAPI y las carpetas conocidas usan APIs de Windows. El core es multiplataforma.
- Toolchain MSVC (Visual Studio Build Tools con «Desarrollo de escritorio con C++»).

## Compilar y ejecutar

Ejecutar en modo desarrollo. `desktop` es el miembro por defecto, y las dependencias se optimizan incluso en debug:

```powershell
cargo run
```

Release normal (`target/release`):

```powershell
cargo build --release
```

Release rápida, con el backend gráfico `gpui-fast` (`target/fast`):

```powershell
cargo build --release --features fast --target-dir target/fast
```

Para compilar o probar una sola crate, por ejemplo el cronograma:

```powershell
cargo test -p bix_cronograma
```

### Perfiles

| Perfil | Configuración | Motivo |
|---|---|---|
| `dev` | Dependencias con `opt-level = 2` y sin debuginfo | SurrealDB y GPUI corren casi a velocidad de release, mientras las crates de BIX compilan rápido y conservan su debuginfo |
| `release` | `lto = true`, `codegen-units = 1`, `opt-level = 3`, `panic = "abort"`, `strip = true` | El binario más rápido y más pequeño posible |

## Pruebas y calidad

```powershell
cargo fmt --all
```
```powershell
cargo clippy --workspace --all-targets
```
```powershell
cargo test --workspace
```

- **Tests de reglas sin BD**: costos, redondeo, fechas, CPM, plazo y valorizado.
- **Tests contra SurrealDB embebida**: carga, guardado, transferencia `.bix` y cronograma.
- **Tests de UI headless** (`#[gpui_kit::test]`).
- **Lint de consultas**: cada `.surql` y cada regla lanzada se comprueban contra el esquema (`query_lint`).
- **Clippy estricto contra copias innecesarias**: `redundant_clone`, `implicit_clone`, `needless_pass_by_value`, `needless_collect`, `large_types_passed_by_value` y `unused_dependencies`.

## Rendimiento

El rendimiento es un requisito, no un extra. Algunas decisiones del core:

- **Índices sin copias**: `IndexedSnapshot` usa `hashbrown::HashTable` con posiciones, que se comparan contra el id o el nombre original. No hay ids ni nombres duplicados en cada recarga.
- **CPM sobre CSR**: el grafo de dependencias se guarda en listas compactas. El cálculo reutiliza un buffer de trabajo y no reserva memoria en cada pasada. Los enlaces determinantes se guardan como un vector denso, no como un conjunto con hash.
- **Estructuras densas** (`Vec` indexado por posición) en lugar de mapas en las rutas calientes: costos de subpartidas y cronograma de adquisiciones.
- **Calendario en O(log H)**: días laborables entre dos fechas sin recorrer día por día.
- **Valorizado por rangos**: cada partida reparte su costo solo entre los periodos que toca.
- **Nunca en el hilo de la UI**: las consultas y los cálculos pesados se ejecutan en Tokio.
- `FxHash` para claves internas y el allocator de SurrealDB activado.

## Datos y formato `.bix`

- Cada proyecto vive en SurrealDB, ya sea embebida en el equipo o en un servidor. El esquema está en [`core/bix_comun/src/schema/`](core/bix_comun/src/schema/).
- **Sin migraciones**: el esquema solo agrega definiciones compatibles (`DEFINE … IF NOT EXISTS`), así que un proyecto antiguo abre sin convertirse.
- **`.bix`** es el archivo de intercambio y respaldo del proyecto completo (presupuesto y cronograma). Se lee también el formato anterior.
- Los **plugins** como `bix_conversiones` se comunican con BIX por stdin/stdout mediante `bix_backup::plugin`.

## Idiomas

La interfaz está en **español** e **inglés**, con [`rust-i18n`](https://crates.io/crates/rust-i18n). Los textos viven en [`ui/desktop/locales/`](ui/desktop/locales/) (`es.yml` y `en.yml`) y los comparten todas las crates de UI. Un test verifica que cada clave exista en los dos idiomas. El core no traduce nada: recibe los textos ya resueltos (`Words` y `labels`).

## Convenciones

1. **Core o UI**: si calcula, guarda, valida o genera un archivo, va en el core. Si dibuja o reacciona a un clic, va en la UI.
2. **Módulo antes que crate**: una crate nueva solo se justifica si otro programa la necesita por separado o si es un bloque grande con dependencias propias.
3. **Nombres**: los módulos de dominio van en español (`presupuesto`, `cronograma`, `proyecto`) y el código y los comentarios en inglés. Las crates usan el prefijo `bix_`.
4. **Sin ciclos ni duplicados**: antes de escribir un helper, busca en `bix_calc`, `bix_comun`, `bix_ui` y `bix_app`.
5. **Una regla, un lugar**: el redondeo, las fechas y las reglas de costo existen solo en `bix_calc`.
6. **Nada que gaste CPU o RAM sin una razón clara.**

## Versionado

El esquema de versión es `AAAA.0.N` y la versión vive en `workspace.package.version` de [`Cargo.toml`](Cargo.toml). Sube con cada cambio. La actual es **2026.0.13**.

## Documentación

| Documento | Contenido |
|---|---|
| [`ARQUITECTURA.md`](ARQUITECTURA.md) | Arquitectura completa: crates, módulos, dependencias y reglas para crecer |
| [`core/README.md`](core/README.md) | El core en detalle: jerarquía, módulos por crate y cómo compilar cada uno |
| [`ui/ARQUITECTURA_UI.md`](ui/ARQUITECTURA_UI.md) | La interfaz: pantallas, componentes y patrones |
| [`ejemplos/FORMATO_CSV.md`](ejemplos/FORMATO_CSV.md) | Formato de importación CSV |

---

<div align="center">

Hecho en Rust 🦀 · © 2026 JHERSON

</div>
