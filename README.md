<div align="center">

# Metra

**Software libre y nativo en Rust para presupuestos y cronogramas de obra.**

[![Licencia: GPL v3](https://img.shields.io/badge/Licencia-GPLv3-blue.svg)](LICENSE)
[![Versión](https://img.shields.io/badge/Versión-2026.9.7-2563eb)](https://github.com/JHERSONMANUEL/metra/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-1.101%2B%20%C2%B7%20Edition%202024-b7410e)](https://www.rust-lang.org/)
[![Base de datos: Turso](https://img.shields.io/badge/BD-Turso%20(Rust%20puro)-10b981)](https://turso.tech/)
[![Plataforma](https://img.shields.io/badge/Plataforma-Windows%20x64-0078d4)](https://github.com/JHERSONMANUEL/metra/releases/latest)

[Descargar última versión](https://github.com/JHERSONMANUEL/metra/releases/latest) · [Arquitectura](ARQUITECTURA.md) · [Formato CSV](ejemplos/FORMATO_CSV.md) · [Licencia GPL v3](LICENSE)

</div>

---

**Metra** es una aplicación de escritorio de alto rendimiento escrita en **Rust** para la elaboración, análisis, programación y control de **presupuestos y cronogramas de obra** en ingeniería civil y construcción.

Nace con el objetivo de ofrecer una herramienta **rápida, moderna, abierta y autocontenida** que unifique en un solo lugar el presupuesto, los análisis de costos unitarios (ACU), los metrados, el cronograma Gantt, la ruta crítica, la curva S y la generación de reportes para expediente técnico.

---

## Trabajo local y colaborativo con Turso (Rust puro)

Metra utiliza **[Turso](https://turso.tech/)**, una base de datos moderna compatible con SQLite **escrita completamente en Rust**, lo que permite trabajar tanto de forma individual como en equipo sin perder velocidad:

- **Uso 100 % local (offline-first):** Funciona sin conexión a internet y sin instalar servidores, motores de base de datos ni dependencias externas. Tus proyectos se guardan localmente en tu equipo con acceso instantáneo.
- **Trabajo colaborativo en equipo:** Gracias a la sincronización embebida con **Turso Cloud**, varios ingenieros pueden colaborar sobre los mismos proyectos con sincronización bilateral, manteniendo la fluidez de una base local incluso si la conexión es inestable.
- **Cero dependencias externas en Windows:** Se distribuye como un único ejecutable nativo (`metra.exe`) que no requiere Visual C++ Redistributable ni *runtimes* adicionales.

---

## Funcionalidades Principales

### 1. Presupuestos de Obra
- **Hoja de presupuesto jerárquica:** Títulos, subtítulos, partidas, metrados y cálculo automático de parciales y subtotales en tiempo real.
- **Análisis de Costos Unitarios (ACU):** Mano de obra, materiales, equipos y subpartidas anidadas con actualización inmediata.
- **Metrados y acero:** Hojas de metrados detallados, cálculo de acero por partida y especificaciones técnicas.
- **Insumos, Gastos Generales y Pie de Presupuesto:** Relación consolidada de insumos, estructura de gastos generales, utilidades e impuestos.
- **Fórmula Polinómica:** Agrupamiento de índices unificados y validación de coeficientes.
- **Portapapeles inteligente:** Copiado y pegado de partidas y estructuras completas incluso entre distintos proyectos o bases de datos.

### 2. Cronograma y Programación
- **Diagrama de Gantt y Ruta Crítica (CPM/PERT):** Dependencias entre tareas, holguras y ajuste automático al plazo contractual.
- **Calendarios laborales:** Gestión de días hábiles, jornadas y feriados.
- **Cronograma valorizado y programación de insumos:** Distribución económica por periodo (**curva S**), adquisiciones y recursos diarios.
- **Exportación a MS Project:** Generación de archivos XML compatibles con Microsoft Project.

### 3. Reportes e Interoperabilidad
- **PDF vectoriales nativos:** Reportes listos para expediente técnico generados con `krilla`, sin depender de navegadores ni motores externos.
- **Excel (`.xlsx`) y CSV:** Exportación formateada con `rust_xlsxwriter` e importación desde Excel/CSV (ver [`ejemplos/FORMATO_CSV.md`](ejemplos/FORMATO_CSV.md)).
- **Formato `.metra`:** Respaldo e intercambio completo de proyectos (presupuesto + cronograma) comprimido con `zstd`.
- **Compatibilidad con Delphin Express:** Importación desde `.sqlite` y lectura/exportación de archivos `.dprj`.

### 4. Asistentes de IA y Experiencia de Usuario
- **Asistentes de IA contextuales:** Apoyo para presupuesto y cronograma basado en propuestas estructuradas (nada se modifica sin tu confirmación) y memoria por proyecto.
- **Interfaz nativa rápida (`gpui-kit`):** Pestañas estilo CAD, tema claro/oscuro, tablas redimensionables de alto rendimiento, auto-actualizador con verificación SHA-256 e idioma español/inglés.

---

## Descarga rápida (Windows x64)

Si solo quieres usar **Metra** sin compilar nada, descarga la última versión desde [GitHub Releases](https://github.com/JHERSONMANUEL/metra/releases/latest):

- **`Metra-Setup-<versión>.exe`**: Instalador de Windows (instalación por usuario, sin requerir permisos de administrador).
- **`Metra-<versión>-portable.zip`**: Versión portable lista para descomprimir y ejecutar.

---

## Plataformas

Metra separa estrictamente su núcleo de negocio en Rust (`core/`, 12 crates sin interfaz) de la capa visual (`ui/`):

| Plataforma | Interfaz | Tecnología | Estado |
| :--- | :--- | :--- | :--- |
| **Windows (x64)** | Escritorio nativo (`ui/metra/desktop`) | `gpui-kit` | **Activo** (instalador `.exe` y ZIP portable) |
| **macOS / Linux** | Escritorio nativo | `gpui-kit` | *Planificado* |

---

## Compilar desde el código fuente

### Requisitos previos
- **Rust** `1.101.0` o superior (Edition `2024`, toolchain `x86_64-pc-windows-msvc` en Windows).
- **Visual Studio Build Tools** (MSVC) para compilar dependencias nativas en Windows.
- **Inno Setup 6** *(opcional, para generar el instalador `.exe`)*: `winget install JRSoftware.InnoSetup`.

### Comandos principales

```powershell
# Ejecutar en modo desarrollo
cargo run

# Verificación estricta de todo el workspace (0 warnings)
cargo clippy --workspace -- -D warnings

# Ejecutar pruebas del workspace
cargo test --workspace

# Compilar binario optimizado de release (target\release\metra.exe)
cargo build --release -p metra

# Compilar y empaquetar release completo (instalador + ZIP portable + latest.json)
.\release\release.ps1
```

---

## Cómo contribuir

**Metra** es un proyecto abierto y toda colaboración es bienvenida, tanto desde la ingeniería civil como desde el desarrollo de software:

- **Ingenieros y usuarios:** prueba la aplicación, reporta errores, sugiere mejoras o comparte casos reales de presupuestos y cronogramas abriendo un [Issue](https://github.com/JHERSONMANUEL/metra/issues).
- **Desarrolladores (Rust / GPUI / Turso):** revisa [`ARQUITECTURA.md`](ARQUITECTURA.md) para conocer la estructura del workspace y envía un *Pull Request*.

---

## Documentación Técnica

- [**ARQUITECTURA.md**](ARQUITECTURA.md): Organización del monorepo, catálogo de crates, grafo de dependencias y reglas de diseño.
- [**ejemplos/FORMATO_CSV.md**](ejemplos/FORMATO_CSV.md): Especificación del formato CSV para importación de presupuestos.

---

## Licencia

Este proyecto es software libre bajo la licencia **GNU General Public License v3.0 (GPL-3.0)**. Consulta el archivo [LICENSE](LICENSE) para más detalles.
