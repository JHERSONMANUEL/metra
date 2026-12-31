# Mapeo Delphin Express: SQLite ↔ `.dprj` (MS-NRBF) ↔ Metra (`.metra`)

Validado contra el par real del mismo proyecto:
- **`.dprj`**: `MEJORAMIENTO DEL PARQUE VIRGEN .dprj` (1 187 439 bytes, 50 clases NRBF, ida y vuelta byte a byte idéntica).
- **`.sqlite`**: `ejemplos/IMAZA 26-06-2026.sqlite` (proyecto `"MEJORAMIENTO DEL PARQUE VIRGEN DE LAS MERCEDES..."`: 76 títulos, 168 partidas, 966 filas de ACU, 8 líneas de pie, 168 programaciones).

## 1. Librerías .NET del flujo NRBF

| `library_id` | Ensamblado (`BinaryLibrary`) |
|---|---|
| `2` | `DelphinEntities, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null` |
| `3` | `DelphinPersistence, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null` |
| `644` (opcional) | `MyGanttChartCore, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null` |

## 2. Convención de identificadores

Todos los IDs de entidad usan **prefijo de 2 letras + 10 dígitos** (`0000000001`), salvo ubigeo (`15`, `1501`, `150133`, `15013301`) y `TituloPie.id_titulo` (`Int64` secuencial):

| Prefijo | Entidad `.dprj` | Tabla SQLite |
|---|---|---|
| `PR` | `Proyecto` | `proyecto.id_proyecto` |
| `PP` | `Presupuesto` | `presupuesto.id_presupuesto` |
| `CU` | `CostoUnitario` (título o partida) | `costo_unitario.id_costounitario` / `titulo.id_titulo` |
| `SU` | `SubtotalCosto` | `subtotal_costounitario.id_subtotal` |
| `CO` | `ComposicionCosto` | `composicion_costounitario.id_composicion` |
| `LP` | `ListaPrecio` | `lista_precio.id_listaprecio` |
| `UN` | `Unidad` | `unidad.id_unidad` |
| `TC` | Tipo de costo (`TC0000000001..05`) | `tipo_costo.id_tipocosto` |
| `PG` | `ProgramacionCosto` | `programacion_costo.id_programacion` |
| `PT` | `Propietario` | `propietario.id_propietario` |
| `IN` | `Infraestructura` | `infraestructura` |
| `CL` | `Clase` (índice unificado) | `clase` |
| `SC` | `Proveedor` (subclase) | `subclase` |
| `EL` | `Diccionario` | `diccionario` |
| `US` | Usuario (`US0000000001`) | `usuario.id_usuario` |

## 3. Raíz: `Delphin.Entidades.ProyectoExport` (13 campos, lib 2)

| Campo `.dprj` | Tipo NRBF | Origen SQLite / Metra |
|---|---|---|
| `insumos` | `List<ListaPrecio>` | Insumos únicos del proyecto (`ProjectFile.inputs`) |
| `unidades` | `PersistentList<Unidad>` | Unidades únicas usadas por partidas e insumos |
| `indices` | `List<Clase>` | Índices unificados (`Input.index`) |
| `proveedores` | `List<Proveedor>` | Subclase por defecto (`SC0000000001` «SIN CLASIFICAR») |
| `utcs` | `PersistentList<UnidadTipoCosto>` | Pares `(id_unidad, id_tipocosto)` usados |
| `diccionarios` | `PersistentList<Diccionario>` | Entradas de diccionario por insumo |
| `proyecto` | `Ref(Proyecto)` | `proyecto` / `ProjectFile.project` |
| `infraestructura` | `Ref(Infraestructura)` | Infraestructura por defecto (`IN0000000001`) |
| `propietario` | `Ref(Propietario)` o `null` | `propietario` / `project.client` |
| `departamento` | `Ref(Departamento)` o `null` | `departamento` / `project.department` |
| `provincia` | `Ref(Provincia)` o `null` | `provincia` / `project.province` |
| `distrito` | `Ref(Distrito)` o `null` | `distrito` / `project.district` |
| `localidad` | `Ref(Localidad)` o `null` | `localidad` / `project.address` |

## 4. `Delphin.Entidades.Proyecto` (37 campos, lib 2)

| Campo `.dprj` | Tipo NRBF | Tabla `proyecto` | Campo Metra |
|---|---|---|---|
| `id_proyecto` | `String` | `id_proyecto` | `PR0000000001` |
| `id_usuario` | `String` | `id_usuario` | `US0000000001` |
| `id_infraestructura` | `String` | `id_infraestructura` | `IN0000000001` |
| `id_propietario` | `String` / `null` | `id_propietario` | `PT0000000001` si hay `client` |
| `id_ubicacion` | `String` | — | `"Si"` |
| `nombre_proyecto` | `String` | `nombre_proyecto` | `project.name` |
| `id_departamento` / `provincia` / `distrito` / `localidad` | `String` / `null` | `id_*` | Códigos de ubicación |
| `es_plantilla` | `String` | `es_plantilla` | `"N"` |
| `fecha_proyecto` / `fecha_inicio` / `fecha_fin` | `String` (`dd/mm/yyyy`) | `fecha_*` | `project.start_date`, `end_date` |
| `duracion` | `Int32` | `duracion` | `project.term_days` |
| `id_unidadtiempo` | `String` | — | Unidad de días (`UN...`) |
| `trabaja_sabado` / `trabaja_domingo` | `String` (`"S"`/`"N"`) | `trabaja_*` | `schedule.workdays` bits 5 y 6 |
| `numero_region` / `anio_base` / `mes_base` | `Int32` | `numero_region`, `anio_base`, `mes_base` | `formula.area`, `formula.month` |
| `Presupuestos` | `PersistentList<Presupuesto>` | `presupuesto` | 1 presupuesto del proyecto |
| `FeriadosNew` | `PersistentList<INonWorkingDay>` | `excepcion` | Lista vacía (ver §9) |
| `Dependencias` | `PersistentList<ITaskDependency>` | `dependencia_tarea` | Lista vacía (ver §9) |
| `tipo_gasto`, `modalidad_ejecucion`, `clear_resumen`, `fin_periodo` | `String` / `Int32` | — | `"PR"`, `"C"`, `"S"`, `-1` |

## 5. `Delphin.Entidades.Presupuesto` (33 campos, lib 2)

| Campo `.dprj` | Tipo NRBF | Tabla `presupuesto` | Campo Metra |
|---|---|---|---|
| `id_presupuesto` | `String` | `id_presupuesto` | `PP0000000001` |
| `nombre_presupuesto` | `String` | `nombre_presupuesto` | `project.name` |
| `costo_directo` | `Decimal` | `costo_directo` | Suma de parciales de partidas |
| `porcentaje_gasto` / `utilidad` / `igv` | `Decimal` | `porcentaje_*` | Detectados del pie (`footer`) |
| `monto_gasto` / `utilidad` / `igv` | `Decimal` | — | Calculados del pie |
| `parcial_presupuesto` / `total_presupuesto` | `Decimal` | `total_presupuesto` | Total final del pie |
| `Costos` | `List<CostoUnitario>` | `titulo` + `costo_unitario` raíz | Nodos raíz del árbol de partidas |
| `TitulosPie` | `PersistentList<TituloPie>` | `titulo_pie` | `ProjectFile.footer` |
| `TitulosIndice` / `TitulosGasto` | `List<...>` | `titulo_indice` / `titulo_gasto` | Vacías |
| `start_date` / `end_date` / `duracion` | `DateTime` / `Int32` | — | Rango del cronograma |

## 6. `Delphin.Entidades.CostoUnitario` (84 campos, lib 2)

En `.dprj` **títulos y partidas comparten la misma clase `CostoUnitario`**, estructurados en árbol mediante `Subcostos: List<CostoUnitario>`:

| Campo `.dprj` | Tipo NRBF | Título | Partida |
|---|---|---|---|
| `id_costounitario` | `String` | `CU0000000001`… | `CU0000000002`… |
| `descripcion_costo` | `String` | `item.name` | `item.name` |
| `numeracion_costo` | `String` | `item.code` | `item.code` |
| `posicion_costo` | `Int64` | Índice entre hermanos | Índice entre hermanos |
| `id_unidad` / `unidad_export` | `String` / `Ref(Unidad)` | `null` / `null` | Unidad de la partida |
| `costo_unitario` / `cantidad` / `parcial_costo` | `Decimal` | `0`, `0`, suma hijos | `cu`, `metrado`, `parcial` |
| `magnitud_unidadtiempo` / `productividad` | `Double` | `8.0`, `1.0` | `hours_per_day`, `productivity` |
| `Subcostos` | `List<CostoUnitario>` | Hijos directos | Vacía (`_size = 0`) |
| `Subtotales` | `List<SubtotalCosto>` | Vacía (`_size = 0`) | 5 subtotales (`TC01..TC05`) |
| `Programaciones` | `PersistentList<ProgramacionCosto>` | Vacía | 1 `ProgramacionCosto` con fechas/días |
| `start_date` / `end_date` / `duracion` / `porcentaje_avance` | `DateTime` / `Int32` / `Single` | Rango hijos | Fechas, días y avance de la partida |
| `Presupuesto` / `id_presupuesto` | `Ref(Presupuesto)` / `String` | Referencia al presupuesto | Referencia al presupuesto |
| `Metrados` / `Dependencias` / `Responsables` | `PersistentList<...>` | Vacías | Vacías (ver §9) |
| `factor*` / `total*` (40 campos acero) | `Decimal` | `"0"` | `"0"` |

> **Fechas .NET (`DateTime`)**: `Int64`/`UInt64` de ticks de 100 ns desde `0001-01-01T00:00:00` (`DateTimeKind = Unspecified`, bits altos = 0). `ticks = days_since_0001_01_01 * 864_000_000_000`.

## 7. `SubtotalCosto` (10 campos) y `ComposicionCosto` (29 campos)

- Cada partida lleva 5 `SubtotalCosto` (`TC0000000001` Mano de obra, `TC0000000002` Materiales, `TC0000000003` Equipos, `TC0000000004` Subcontratos, `TC0000000005` Subpartidas), cada uno con `CostoUnitario = Ref(partida)` y `Composiciones: PersistentList<ComposicionCosto>`.
- Cada `ComposicionCosto` apunta por `MemberReference` a `Subtotal`, `ListaPrecio` (insumo) y `unidad_export`, con:
  - `personal_base` (`Double`): `crew_size` (0 para materiales).
  - `cantidad_composicion` (`Double`): `quantity`.
  - `costo_composicion` (`Decimal`): `price` (o base de mano de obra si `%mo`).
  - `parcial_composicion` (`Decimal`): `partial`.
  - `porcentaje_desperdicio` (`Decimal`): `waste`.
  - `es_composiciondependiente` (`String`): `"S"` para `%mo`, `"N"` para el resto.
  - `Subtotales`: `List<SubtotalCosto>` (vacía en insumos simples; con subtotales anidados para subpartidas).

## 8. `TituloPie` (16 campos, lib 2)

| `tipo_titulo` | Significado | Campos usados |
|---|---|---|
| `"C"` | Porcentaje sobre Costo Directo | `porcentaje_titulo`, `costo_titulo`, `formula = ""` |
| `"F"` | Fórmula libre | `formula` (`[costo_directo] + [user_...]`), `costo_titulo` |
| `"X"` | Porcentaje sobre fórmula | `formula`, `porcentaje_titulo`, `costo_titulo` |
| `"V"` | Monto fijo | `costo_titulo`, `porcentaje_titulo = 0`, `formula = ""` |

## 9. Casos no observados en la muestra (reportados al usuario)

En `MEJORAMIENTO DEL PARQUE VIRGEN .dprj`, `FeriadosNew`, `Dependencias` (`DbDependencia` e `ITaskDependency`) y `TareaResponsable` tienen **0 instancias** (listas vacías), por lo que sus esquemas internos de clase no aparecen en el archivo de muestra. Según las restricciones del proyecto, **no se adivinan sus campos**:
- Si un proyecto de Metra tiene **predecesoras** o **feriados**, el escritor `.dprj` los reporta explícitamente en `notes` para que el usuario sepa que no se incluyeron hasta disponer de un `.dprj` de muestra que los contenga.
- Los **gastos generales detallados** (`overheads`), **metrados desagregados** (`quantities`/`steel`) y **monomios de fórmula polinómica** también se reportan cuando están presentes.
