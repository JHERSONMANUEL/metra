# `core/metra`

Lógica de dominio exclusiva de `metra.exe` (sin interfaz).

- `metra_presupuesto`: mutaciones de presupuesto (`BudgetChange`, `BudgetStore`), recarga incremental (`reload`), revisión previa (`review`), fórmula polinómica (`formula`), reportes e importación Excel/CSV (`reportes`), gestión de catálogos globales (`catalogs`, `CatalogStore`) y asistentes IA de presupuesto (`ia`).
- `metra_transferencia`: puente mínimo para exportar e importar proyectos completos en formato `.metra` (`TransferStore`), uniendo `metra_presupuesto` y `metra_cronograma` sin crear dependencias entre ellos.
