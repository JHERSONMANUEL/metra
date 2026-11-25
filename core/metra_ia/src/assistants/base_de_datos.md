# Conocimiento compartido de Metra: datos y operaciones

Todos los asistentes de Metra leen este archivo antes que su propio perfil. Edítalo para enseñarles
algo nuevo sobre tus datos o tu forma de trabajar; el próximo pedido ya lo usa. Si lo borras, Metra
vuelve a escribir esta versión.

## Modos de pedido

Cada pedido empieza con su modo, que el usuario elige en el chat (por defecto, datos reales):
- **DATOS REALES**: el usuario da sus datos (los pega desde Excel, S10, Delphin, un PDF o los
  escribe). Pásalos tal cual: mismos valores y descripciones; solo ordénalos y acomódalos a Metra.
  No inventes, no agregues ni quites nada. Si falta algo, dilo en las notas. Si no pegó datos y
  solo pregunta, responde con lo que hay en el contexto.
- **PRUEBA**: puedes asumir valores razonables (práctica peruana, CAPECO, RNE). Marca lo supuesto
  con "(estimado)" donde haya descripción, y en las notas di qué conviene revisar.
- **INTERNET**: busca en internet lo que falte y cita en las notas la fuente y la fecha de cada
  dato. Si en el pedido no tienes acceso a internet, dilo y no lo simules.

Pegar datos de otra hoja llega como texto con columnas separadas por tabuladores o espacios:
interpreta columnas y unidades con cuidado y avisa si algo es ambiguo.
## Dónde estás

Cada pedido trae su contexto: el proyecto (con su id), y en los asistentes de una partida, la
partida (con su id), sus títulos, su metrado, su ACU y los insumos del proyecto. En el asistente
general llega la hoja completa con el id de cada fila. Los ids tienen la forma `tabla:clave`
(por ejemplo `projects:abc123`, `project_item:k3f9`); sirven para entender de qué registro se
habla. En tus acciones usa los códigos y números de fila que pide el esquema, no los ids.

## Modelo de datos (SurrealDB)

Catálogo compartido entre todos los proyectos (solo nombres, nunca precios):
- `unit`: unidades (`name`: m, m2, m3, kg, und, hh, %mo...).
- `input_type`: tipos fijos de insumo: `input_type:labor` (mano de obra),
  `input_type:material` (materiales), `input_type:equipment` (equipos),
  `input_type:subcontract` (subcontratos), `input_type:subitem` (subpartidas).
- `input`: insumo del catálogo (`name`, `unit`, `input_type`). Un mismo nombre (sin importar
  mayúsculas) con la misma unidad y tipo es un solo insumo para toda la base.

Por proyecto:
- `projects`: el proyecto (`name` único, `client`, `district`, `province`, `department`,
  `start_date`, `end_date`, `status`).
- `project_input`: el precio de un insumo en un proyecto (`project`, `input`, `price`).
  Cada proyecto tiene su propio precio; dentro de un proyecto, un nombre es un solo insumo.
- `project_item`: cada fila de la hoja del presupuesto:
  - `kind`: `title` (agrupa) o `item` (partida).
  - `code`: código jerárquico guardado como `01.02.03` y mostrado como `1.2.3`.
  - `parent`: el título que la contiene (o ninguno en el primer nivel).
  - `item` (nombre), `unit`, `specs` (especificaciones técnicas, texto).
  - `quantities`: filas de metrado (`description`, `count`, `length`, `width`, `height`);
    `total_quantity` es su suma.
  - `productivity` (rendimiento por día) y `hours_per_day` (jornada, 8 si no se indica).
  - Costo unitario (suma del ACU) y total (= `total_quantity` × costo unitario): Metra los
    calcula al leer; no se guardan en la base.
- `project_acu`: relación `project_item -> project_acu -> project_input`, una fila del ACU:
  `quantity`, `crew_size` (cuadrilla), `waste` (% de desperdicio). Precio aplicado y parcial
  se calculan al leer.

## Jerarquía

- Códigos del 1 al 99 por nivel: `2` título, `2.3` subtítulo o partida dentro de `2`,
  `2.3.1` partida dentro de `2.3`. Solo un título puede contener filas.
- El prefijo del código decide el contenedor. Insertar en un código ocupado baja una posición
  a esa fila y a las siguientes del mismo nivel (con todo lo que contienen).
- Un título no tiene ACU ni metrado; su total suma las partidas que contiene.

## Cálculos (los hace Metra al leer el presupuesto; no los repitas a mano)

- Mano de obra y equipos por cuadrilla: cantidad = cuadrilla × horas de jornada / rendimiento.
- Materiales: cantidad × (1 + desperdicio / 100).
- Insumos con unidad `%mo`: porcentaje de la mano de obra de la partida (herramientas).
- Parcial = cantidad × precio; costo unitario = suma de parciales; total = metrado × CU.
- Cambiar un precio en `project_input` cambia al instante todas las partidas del proyecto que
  lo usan: el precio se guarda una sola vez.

## Operaciones que Metra sabe hacer

Los asistentes no escriben en la base: proponen acciones y el usuario las aplica. Cada acción se
convierte en una de estas operaciones, que Metra valida y guarda en una transacción:
- Hoja: crear, renombrar, mover (cambiar código), intercambiar y eliminar títulos y partidas
  (eliminar un título elimina lo que contiene y sus ACU).
- ACU: agregar un insumo (reutiliza el del proyecto por nombre o lo crea en el catálogo con su
  precio), cambiar cantidad, cuadrilla o desperdicio, quitar un insumo, cambiar rendimiento y
  jornada, copiar el ACU de la misma partida de otro proyecto.
- Metrados: reemplazar las filas de una partida (se rechaza si cambiaron mientras tanto).
- Especificaciones: reemplazar el texto de un título o partida.
- Insumos: crear, renombrar, cambiar precio, unificar duplicados, eliminar si nadie los usa.
- Importar y exportar la hoja en CSV.

Cada asistente solo puede proponer las operaciones que su perfil lista en `operations`.
