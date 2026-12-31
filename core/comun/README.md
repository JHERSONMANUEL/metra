# `core/comun`

Crates sin interfaz compartidos por **dos o más** ejecutables de Metra. Si una lógica la usa un solo `.exe`, no va aquí.

- `metra_calc`: reglas puras de redondeo, cálculo de costos y calendario laboral (`Date`, `Calendar`, `MAX_TERM_DAYS`, `term_days`).
- `metra_backup`: formato binario `.metra` (`ProjectFile`) y protocolo de pipe para plugins.
- `metra_documento`: modelo de datos de documentos, páginas y tablas CSV (sin motor de renderizado).
- `metra_comun`: tipos transversales (`RecordId`, `DbError`, `DomainError`, `Rule`, `Words`, `texto`, `verificado`).
- `metra_datos`: modelo de lectura del presupuesto (`BudgetItem`, `BudgetSnapshot`, `IndexedSnapshot`, `Amount`, `BudgetRepository`, costeo, `item_input_costs`, `ReportHeader` y `document`).
- `metra_conexion`: conexión SurrealDB (SurrealKV embebido y servidor WebSocket), autenticación, `Session`, namespaces/bases, proyectos y protocolo de lanzamiento de plugins (`launch`).
- `metra_ia`: base común de asistentes IA (cliente HTTP/Claude Code, contexto, memoria en BD, perfiles YAML y trait `Answer`).
