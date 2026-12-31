# Metra

**Metra** es una aplicación nativa de alto rendimiento escrita en **Rust** para la elaboración, análisis, programación y control de **presupuestos y cronogramas de obra** en ingeniería civil y construcción.

---

## ¿Para qué sirve y cuál es su objetivo?

En proyectos de construcción, los ingenieros de costos y presupuestos suelen depender de herramientas pesadas, fragmentadas o basadas en tecnologías antiguas que separan el presupuesto del cronograma y dificultan la interoperabilidad.

El objetivo de **Metra** es ofrecer una plataforma **rápida, moderna, autocontenida y multiplataforma** que unifique todo el flujo técnico del proyecto:

- **Velocidad nativa real:** Cálculos instantáneos de partidas, análisis de costos unitarios (ACU), insumos y ruta crítica sin congelar la interfaz.
- **Un solo flujo de trabajo:** Conecta directamente el presupuesto de obra con el cronograma Gantt, el valorizado, la curva S, los insumos y la generación de reportes finales.
- **Cero dependencias externas en Windows:** Se distribuye como un único ejecutable nativo (`metra.exe`) que no requiere instalar *runtimes*, Visual C++ Redistributable ni bases de datos aparte.
- **Trabajo local y en la nube:** Funciona 100 % offline con base de datos embebida **Turso** (compatible con SQLite en Rust puro) y soporta sincronización con **Turso Cloud** para trabajo colaborativo.

---

## Funcionalidades Principales

### 1. Presupuestos de Obra
- **Hoja de presupuesto jerárquica:** Títulos, subtítulos, partidas, metrados y cálculo automático de parciales y subtotales.
- **Análisis de Costos Unitarios (ACU):** Mano de obra, materiales, equipos y subpartidas con actualización en tiempo real.
- **Metrados y acero:** Hojas de metrados detallados y cálculo de acero por partida, además de especificaciones técnicas.
- **Insumos, Gastos Generales y Pie de Presupuesto:** Relación consolidada de insumos, estructura de gastos generales, utilidades e impuestos.
- **Fórmula Polinómica:** Agrupamiento de índices unificados y validación de coeficientes.
- **Portapapeles inteligente:** Copiado y pegado de partidas/estructuras incluso entre proyectos o bases de datos distintas.

### 2. Cronograma y Programación
- **Diagrama de Gantt y Ruta Crítica (CPM/PERT):** Dependencias entre tareas, holguras y ajuste automático de plazo.
- **Calendarios laborales:** Gestión de días hábiles, feriados y jornadas.
- **Cronograma valorizado y programación de insumos:** Distribución económica por periodo (curva S), adquisiciones y recursos diarios.
- **Exportación a MS Project:** Generación de archivos XML compatibles con Microsoft Project.

### 3. Reportes, Intercambio e Interoperabilidad
- **PDF vectoriales nativos:** Generación de reportes listos para expediente técnico mediante `krilla` (sin depender de navegadores ni motores externos).
- **Excel (`.xlsx`) y CSV:** Exportación formateada con `rust_xlsxwriter` e importación desde Excel/CSV (ver [`ejemplos/FORMATO_CSV.md`](ejemplos/FORMATO_CSV.md)).
- **Formato propio `.metra`:** Respaldo e intercambio completo de proyectos (presupuesto + cronograma) comprimido con `zstd`.
- **Compatibilidad con Delphin Express:** Importación desde `.sqlite` y lectura/exportación de archivos `.dprj` integrada directamente en la aplicación.

### 4. Asistentes de IA y Experiencia de Usuario
- **Asistentes de IA contextuales:** Soporte integrado para presupuesto y cronograma con propuestas estructuradas y memoria por proyecto.
- **Interfaz nativa con pestañas:** Tema claro/oscuro, tablas redimensionables de alto rendimiento, auto-actualizador con verificación SHA-256 e idioma español/inglés.

---

## Plataformas y Estado Actual

Metra comparte un único núcleo de negocio en Rust (`core/`, 12 crates sin UI) sobre una interfaz nativa de escritorio (`ui/`):

| Plataforma | Rama UI | Tecnología | Estado |
| :--- | :--- | :--- | :--- |
| **Windows (x64)** | Escritorio dedicado (`ui/metra/desktop`) | `gpui-kit` | **Activo** (binario único `metra.exe` + instalador) |
| **macOS / Linux** | Escritorio dedicado | `gpui-kit` | *Planificado* |

---

## Desarrollo, Pruebas y Empaquetado

### Requisitos previos
- **Rust** `1.100.0` o superior (Edition `2024`, toolchain `x86_64-pc-windows-msvc` en Windows).
- **Visual Studio Build Tools** (MSVC) para compilar dependencias nativas en Windows.
- **Inno Setup 6** *(opcional, para generar el instalador `.exe`)*: `winget install JRSoftware.InnoSetup`.

### Comandos principales (Escritorio `gpui-kit`)

```powershell
# Ejecutar en modo desarrollo
cargo run

# Verificación estricta de todos los crates del workspace (0 warnings)
cargo clippy --workspace -- -D warnings

# Ejecutar pruebas del workspace
cargo test --workspace

# Compilar binario optimizado de release (target\release\metra.exe)
cargo build --release -p metra

# Compilar y empaquetar release completo (instalador + ZIP portable + latest.json)
.\release\release.ps1
```

### Artefactos de distribución (`release/dist/`)

Al ejecutar `.\release\release.ps1` se generan automáticamente:
- `Metra-Setup-<versión>.exe`: Instalador de Windows con compresión LZMA2 Ultra64 (instalación por usuario sin requerir privilegios de administrador).
- `Metra-<versión>-portable.zip`: Versión portable lista para descomprimir y ejecutar.
- `latest.json`: Manifiesto con versión y hash SHA-256 de `metra.exe` para el auto-actualizador.

---

## Documentación Técnica

- [**ARQUITECTURA.md**](ARQUITECTURA.md): Arquitectura completa, organización del monorepo, catálogo de crates, grafo de dependencias y reglas de diseño.
- [**ejemplos/FORMATO_CSV.md**](ejemplos/FORMATO_CSV.md): Especificación del formato CSV para importación de presupuestos.

---

## Licencia

Este proyecto está licenciado bajo la **GNU General Public License v3.0 (GPL-3.0)**. Consulta el archivo [LICENSE](LICENSE) para más detalles.
