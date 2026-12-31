# Arquitectura, Organización y Jerarquía de Metra

> **Versión del workspace:** `2026.9.5` · **Lenguaje:** Rust `1.100.0` (Edition `2024`) · **Licencia:** Propietaria

Este documento describe la arquitectura completa de **Metra**, la organización de su monorepo modular, la jerarquía exacta de sus **17 crates del workspace principal** más el **workspace aislado `ui/native`**, sus dependencias internas y las reglas de diseño que rigen el proyecto.

---

## 1. Visión General por Capas

Metra adopta una arquitectura de **núcleo compartido y dos ramas de interfaz independientes**:

1. **Capa de Núcleo (`core/` — `metra-core`, 12 crates):**
   Contiene el 100 % de la lógica de negocio, aritmética de costos y fechas, motor de base de datos **Turso** (SQLite embebido en Rust puro + réplica/sync a Turso Cloud), cálculo de presupuestos, cronograma CPM/PERT, asistentes de IA, generación vectorial de PDF/Excel e importación/exportación (`.metra` y Delphin Express). **No tiene ninguna dependencia de UI ni de APIs de ventanas.**
2. **Rama A — Escritorio Dedicado (`ui/comun/` + `ui/metra/`, 5 crates, `gpui-kit`):**
   Aplicación nativa de escritorio compilada en un único ejecutable (`metra.exe` en Windows) usando `gpui-kit 1.0.0`.
   - **Activo:** Windows (`ui/metra/desktop`).
   - **Planificado:** macOS y Linux dedicados.
3. **Rama B — Multiplataforma Unificada (`ui/native/`, workspace aislado `nsh-app-metra`):**
   Aplicación escrita en Rust puro sobre **Native Shell (`nsh 0.10.0`)** conectada directamente a `core/`. Está excluida del workspace raíz (`exclude = ["ui/native"]`) para aislar completamente sus dependencias y su `Cargo.lock`.
   - **Activo:** Android.
   - **Planificado:** iOS, Web, Windows, macOS y Linux.

```mermaid
flowchart TB
    subgraph Core["Núcleo Compartido — core/ (12 crates, 100% Rust sin UI)"]
        C_Comun["core/comun/ (7 crates)<br/>calc · backup · documento · comun · datos · conexion · ia"]
        C_Metra["core/metra/ (4 crates)<br/>presupuesto · cronograma · delphin · transferencia"]
        C_Imp["core/impresion/ (1 crate)<br/>metra_impresion_core (PDF krilla + Excel)"]
    end

    subgraph Desktop["Rama A: Escritorio Dedicado — gpui-kit (5 crates)"]
        U_Comun["ui/comun/<br/>metra_ui · metra_app · locales (es/en)"]
        U_Screens["ui/metra/<br/>ui_presupuesto · ui_cronograma"]
        U_Bin["ui/metra/desktop<br/>Binario único: metra.exe (Windows)"]
        U_Comun --> U_Screens --> U_Bin
    end

    subgraph Native["Rama B: Multiplataforma — Native Shell / nsh (workspace aislado)"]
        U_Native["ui/native (nsh-app-metra)<br/>Android activo · iOS/Web/Desktop pendientes"]
    end

    Core ==> Desktop
    Core ==> Native
```

---

## 2. Jerarquía de Carpetas del Repositorio

```text
metra/
├── Cargo.toml                         # Workspace raíz (17 crates, perfiles dev/release, lints)
├── Cargo.lock                         # Lockfile del workspace principal (Desktop + Core)
├── rustfmt.toml                       # Reglas de formato de código Rust
├── README.md                          # Propósito, funcionalidades y guía rápida de uso
├── LICENSE                            # Licencia GNU GPL v3.0
├── ARQUITECTURA.md                    # Este documento (arquitectura, jerarquía y crates)
├── .cargo/
│   └── config.toml                    # Flags Windows (+crt-static, x86-64-v2, rust-lld.exe, stack)
├── assets/
│   └── metra-icono-pro2/              # Ícono de la aplicación (metra.ico) para el binario e instalador
├── ejemplos/                          # Presupuesto de muestra (.csv) y FORMATO_CSV.md
├── release/
│   ├── release.ps1                    # Script de compilación release, ZIP portable, Inno Setup y latest.json
│   ├── metra.iss                      # Instalador Windows Inno Setup 6 (compresión LZMA2 Ultra64)
│   └── dist/                          # Artefactos generados (Setup .exe, portable .zip, latest.json)
│
├── core/                              # === NÚCLEO COMPARTIDO (Cero UI) ===
│   ├── comun/                         # Piezas transversales compartidas por todo el dominio
│   │   ├── metra_calc/                # Aritmética pura de costos, redondeo y calendarios (0 deps)
│   │   ├── metra_backup/              # Formato de archivo .metra (modelo + compresión zstd)
│   │   ├── metra_documento/           # Modelo abstracto de reportes y hojas planas (datos puros)
│   │   ├── metra_comun/               # Motor Turso, esquema SQL, triggers, IDs, errores y reglas
│   │   ├── metra_datos/               # Snapshot en memoria del presupuesto, costeo y encabezado PDF
│   │   ├── metra_conexion/            # Conexiones local/Turso Cloud, sesiones, usuarios y proyectos
│   │   └── metra_ia/                  # Asistentes IA: contexto, perfiles YAML, prompts y memoria
│   ├── metra/                         # Motores de dominio de ingeniería y transferencia
│   │   ├── metra_presupuesto/         # Partidas, ACU, metrados, GG, fórmula polinómica y reportes
│   │   ├── metra_cronograma/          # Gantt, CPM/PERT, plazo, valorizado, insumos y MS Project
│   │   ├── metra_delphin/             # Importación SQLite y lectura/exportación .dprj (Delphin Express)
│   │   └── metra_transferencia/       # Puente unificado de importación/exportación .metra (presup + crono)
│   └── impresion/
│       └── metra_impresion_core/      # Motor de salida: PDF vectorial (krilla) y Excel (.xlsx)
│
└── ui/                                # === INTERFACES DE USUARIO ===
    ├── ARQUITECTURA_UI.md             # Notas de diseño y convenciones de la capa UI
    ├── comun/                         # Piezas compartidas de escritorio (gpui-kit)
    │   ├── locales/                   # Traducciones centralizadas (es.yml, en.yml)
    │   ├── metra_ui/                  # Tema, tablas zero-alloc, formularios, iconos y utilidades de archivo
    │   └── metra_app/                 # ProjectContext, puente Tokio, config, DPAPI, impresión, i18n, chat IA
    └── metra/                         # Pantallas y binario de escritorio (gpui-kit)
        ├── ui_presupuesto/            # Pantalla de presupuesto, ACU, metrados, GG, fórmula, reportes e IA
        ├── ui_cronograma/             # Pantalla de Gantt, valorizado, insumos, recursos, calendario e IA
        └── desktop/                   # Binario principal `metra` (ventana, pestañas, inicio, catálogos, updater)
```

---

## 3. Catálogo Detallado de Crates

### 3.1. Núcleo Común (`core/comun/` — 7 crates)

| Crate | Dependencias internas | Responsabilidad principal |
| :--- | :--- | :--- |
| **`metra_calc`** | *(ninguna — 0 deps)* | Reglas aritméticas puras: redondeo exacto de dinero tal como se muestra, cálculo de filas, fechas, calendarios laborales y días hábiles. Garantiza que cualquier herramienta o conversor calcule al centavo igual que Metra. |
| **`metra_backup`** | *(ninguna)* | Define el formato de respaldo e intercambio `.metra` (estructuras serializables, compresión `zstd` y validaciones) sin depender de BD ni UI. |
| **`metra_documento`** | *(ninguna)* | Modelo puro de documentos de reporte y tablas planas (`Document`, hojas, encabezados, configuración de página). Desacopla el dominio de cualquier librería de PDF o Excel. |
| **`metra_comun`** | `metra_calc` | Base de todo el núcleo: conexión y abstracción sobre **Turso** (`turso 0.9.0-pre.10`), esquema SQL (`tables.sql`, `hierarchy.sql`, `catalog.sql`, `unique.sql`), firma de esquema (`bix_meta` + hash FNV-1a), `RecordId`, errores de dominio (`DomainError`, `DbError`, `Rule`) y búsqueda de texto. |
| **`metra_datos`** | `metra_comun`, `metra_calc`, `metra_documento` | Modelo en memoria y snapshot indexado del presupuesto (`BudgetSnapshot`, `IndexedSnapshot`), repositorio de solo lectura, cálculo agregado de costos/pie y construcción de encabezados de reporte. Usa `bumpalo` y `hashbrown` para alto rendimiento. |
| **`metra_conexion`** | `metra_comun`, `metra_calc`, `metra_datos` | Gestión de conexiones locales y remotas (Turso Cloud sync con TLS), sesiones, autenticación (`argon2`), gestión de usuarios/permisos y CRUD/duplicación de proyectos. |
| **`metra_ia`** | `metra_comun`, `metra_datos` | Núcleo de los asistentes de IA para presupuesto y cronograma: construcción de contexto del proyecto, perfiles en YAML (`serde_norway`), propuestas estructuradas, memoria persistente y cliente HTTP (`reqwest` + `rustls`). |

### 3.2. Dominio Metra (`core/metra/` — 4 crates)

| Crate | Dependencias internas | Features opcionales | Responsabilidad principal |
| :--- | :--- | :--- | :--- |
| **`metra_presupuesto`** | `metra_comun`, `metra_datos`, `metra_conexion`, `metra_documento`, `metra_ia` *(opc.)* | `default = ["ia", "excel-import"]` | Motor completo de presupuestos: partidas, títulos, ACU, metrados y acero, subpartidas, gastos generales, pie de presupuesto, fórmula polinómica, portapapeles multi-BD, importación Excel (`calamine`) y generadores de reportes hacia `metra_documento`. |
| **`metra_cronograma`** | `metra_comun`, `metra_datos`, `metra_calc`, `metra_documento`, `metra_ia` *(opc.)* | `default = ["ia"]` | Motor de programación de obra: ruta crítica (CPM/PERT), ajuste de plazo, calendarios, cronograma valorizado y curva S, programación de insumos, recursos diarios y exportación a MS Project XML. |
| **`metra_delphin`** | `metra_backup`, `metra_calc` | — | Motor de interoperabilidad con **Delphin Express** embebido directamente en el núcleo: importación desde `.sqlite` y lectura/exportación binaria MS-NRBF (`.dprj`). |
| **`metra_transferencia`** | `metra_comun`, `metra_conexion`, `metra_backup`, `metra_presupuesto` *(sin features)*, `metra_cronograma` *(sin features)* | — | Puente unificado de exportación e importación de proyectos completos (presupuesto + cronograma) en archivos `.metra`. |

### 3.3. Motor de Impresión y Salida (`core/impresion/` — 1 crate)

| Crate | Dependencias internas | Features opcionales | Responsabilidad principal |
| :--- | :--- | :--- | :--- |
| **`metra_impresion_core`** | `metra_documento` | `pdf`, `excel`, `full` | Convierte los documentos abstractos de `metra_documento` en archivos finales: renderizado PDF vectorial puro en Rust (`krilla` + `skrifa`) y libros Excel formateados (`rust_xlsxwriter`). |

### 3.4. Interfaz de Escritorio — Rama A (`ui/comun/` y `ui/metra/` — 5 crates)

| Crate | Tipo | Dependencias internas clave | Responsabilidad principal |
| :--- | :--- | :--- | :--- |
| **`metra_ui`** | Lib | *(cero deps de `core/`)* | Librería visual sobre `gpui-kit`: temas claro/oscuro, primitivas de tablas zero-alloc redimensionables, formularios, indicadores de estado, iconos y utilidades de sistema de archivos (`windows-sys`). |
| **`metra_app`** | Lib | `metra_ui`, `metra_comun`, `metra_calc`, `metra_datos`, `metra_conexion`, `metra_documento`, `metra_impresion_core` (`full`), `metra_ia` *(opc.)* | Infraestructura compartida de pantallas: `ProjectContext`, puente asíncrono Tokio, configuración local, cifrado DPAPI en Windows, diálogo de impresión/exportación, revisión previa, chat IA (`feature = "ia"`), `i18n` (`es.yml`/`en.yml`) y recuperación diferida de RAM. |
| **`ui_presupuesto`** | Lib | `metra_app`, `metra_ui`, `metra_presupuesto`, `metra_ia`, `metra_documento`, `metra_conexion`, `metra_comun`, `metra_calc` | Pantalla completa de presupuestos: hoja de partidas, portapapeles, panel de detalle (ACU, metrados/acero, especificaciones), insumos, gastos generales, pie, subpartidas, fórmula polinómica, reportes y asistente IA. |
| **`ui_cronograma`** | Lib | `metra_app`, `metra_ui`, `metra_cronograma`, `metra_ia`, `metra_documento`, `metra_datos`, `metra_comun` | Pantalla completa de cronograma: tabla de tareas, diagrama de Gantt interactivo, valorizado, adquisiciones/insumos, recursos diarios, calendario, ajustes y asistente IA. |
| **`metra`** (`ui/metra/desktop`) | **Bin (`metra.exe`)** | `metra_app`, `metra_ui`, `ui_presupuesto`, `ui_cronograma`, `metra_presupuesto`, `metra_transferencia`, `metra_delphin`, `metra_conexion`, `metra_datos`, `metra_comun`, `metra_calc`, `metra_backup`, `metra_documento`, `metra_ia` | Ejecutable único de escritorio: ventana principal, pestañas de proyecto, inicio, gestor de conexiones, lista/formulario de proyectos, catálogos, configuración de IA, auto-actualizador (`sha2` + `reqwest`) y asignador global `mimalloc`. Soporta el feature opcional `fast` (`gpui-kit/gpui-fast`). |

### 3.5. Interfaz Multiplataforma — Rama B (`ui/native/` — workspace aislado)

| Crate | Tipo | Dependencias internas clave | Responsabilidad principal |
| :--- | :--- | :--- | :--- |
| **`nsh-app-metra`** | Bin/Lib (`nsh`) | `metra_calc`, `metra_comun`, `metra_datos`, `metra_conexion`, `metra_presupuesto` *(sin features)*, `metra_cronograma` *(sin features)*, `metra_backup`, `metra_delphin`, `metra_transferencia` | Interfaz multiplataforma con **Native Shell (`nsh 0.10.0`)** en Rust puro. Incluye adaptadores por plataforma en `src/platform.rs`, puente asíncrono en `src/backend.rs` y pantallas nativas en `src/screens/` (`inicio`, `conexion`, `proyectos`, `proyecto_form`, `proyecto_menu`, `presupuesto`, `cronograma`, `transferencia`). |

---

## 4. Grafo de Dependencias Internas

```mermaid
flowchart BT
    calc[metra_calc]
    backup[metra_backup]
    doc[metra_documento]

    comun[metra_comun] --> calc
    datos[metra_datos] --> comun
    datos --> calc
    datos --> doc

    conexion[metra_conexion] --> comun
    conexion --> calc
    conexion --> datos

    ia[metra_ia] --> comun
    ia --> datos

    imp[metra_impresion_core] --> doc
    delphin[metra_delphin] --> backup
    delphin --> calc

    pres[metra_presupuesto] --> comun
    pres --> datos
    pres --> conexion
    pres --> doc
    pres -.->|feature ia| ia

    crono[metra_cronograma] --> comun
    crono --> datos
    crono --> calc
    crono --> doc
    crono -.->|feature ia| ia

    transf[metra_transferencia] --> comun
    transf --> conexion
    transf --> backup
    transf --> pres
    transf --> crono

    ui[metra_ui]
    app[metra_app] --> ui
    app --> conexion
    app --> imp
    app -.->|feature ia| ia

    uipres[ui_presupuesto] --> app
    uipres --> pres
    uicrono[ui_cronograma] --> app
    uicrono --> crono

    desktop["metra (desktop)"] --> uipres
    desktop --> uicrono
    desktop --> transf
    desktop --> delphin

    native["nsh-app-metra (ui/native)"] --> transf
    native --> delphin
```

---

## 5. Decisiones Técnicas Clave

### Persistencia y Esquema (`Turso`)
- **Motor:** `turso 0.9.0-pre.10` (compatible con SQLite, 100 % Rust puro con `simd`, `sync` y `tls-aws-lc`). Permite abrir bases de datos locales en archivo único o sincronizarlas como réplicas embebidas contra **Turso Cloud**.
- **Integridad de esquema:** `core/comun/metra_comun/src/schema.rs` aplica de forma idempotente y transaccional los scripts `tables.sql`, `hierarchy.sql`, `unique.sql` y `catalog.sql`, y sella la tabla `bix_meta` con la versión de Metra, la versión entera del esquema y un fingerprint **FNV-1a** calculado en tiempo de compilación.

### Rendimiento, Memoria y Compilación
- **Perfil `dev` ágil:** `debug = "line-tables-only"` para crates propios y `opt-level = 2` solo en motores críticos (`turso_*`, `gpui*`, `taffy`, `argon2`) para mantener la UI fluida sin ralentizar compilaciones incrementales.
- **Perfil `release` híbrido:** `lto = true`, `strip = true`, `panic = "abort"`, `codegen-units = 1`, con `opt-level = "s"` como base para mantener un binario compacto y `opt-level = 3` en los motores calientes (`metra_calc`, `metra_datos`, `metra_presupuesto`, `metra_cronograma`, `metra_transferencia`, `metra_delphin`, `turso_core`, `turso_sqlite`).
- **Binario autocontenido en Windows (`.cargo/config.toml`):** Enlazado estático del CRT (`+crt-static`) para no requerir *Visual C++ Redistributable*, target `x86-64-v2` y enlazador rápido `rust-lld.exe`.
- **Gestión de memoria:** `mimalloc` como asignador global en escritorio y `bumpalo` en estructuras temporales de cálculo.

---

## 6. Reglas de Arquitectura para Contribuciones

1. **Flujo estrictamente unidireccional:** Ningún crate dentro de `core/` puede importar `gpui-kit`, `nsh-*` ni APIs de interfaz gráfica. Toda lógica de cálculo, SQL, validación o exportación vive en `core/`.
2. **Aislamiento de ramas UI:** `ui/native` debe permanecer excluido del workspace raíz (`exclude = ["ui/native"]`) para evitar conflictos entre `gpui-kit` y `nsh`.
3. **Hilo de UI siempre libre:** Las operaciones de base de datos, red, exportación o IA corren en Tokio; las vistas solo reciben resultados tipados y actualizan estado.
4. **Traducciones centralizadas:** Toda cadena visible en escritorio se define en `ui/comun/locales/es.yml` y `ui/comun/locales/en.yml`.
5. **Dónde colocar cada cambio:**
   - Reglas de negocio, cálculos, SQL/Turso, reportes o conversores → **`core/`**.
   - Interfaz de escritorio Windows (y futuros macOS/Linux dedicados) → **`ui/comun/` y `ui/metra/`**.
   - Interfaz móvil/multiplataforma y adaptadores OS → **`ui/native/`** (aislando detalles de plataforma en `ui/native/src/platform.rs`).
