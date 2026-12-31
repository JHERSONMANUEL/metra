# Formato CSV para importar partidas en Metra

## Columnas

```
Item,Partida,Unidad,Metrado
```

| Columna | Qué va | Ejemplo |
|---|---|---|
| Item | Código jerárquico con puntos, números del 1 al 99 por nivel | `1`, `1.2`, `1.2.3` |
| Partida | Descripción. Si lleva comas o comillas, va entre comillas y cada `"` se escribe `""` | `"Tubería PVC 4"""` |
| Unidad | Vacía en los títulos; obligatoria en las partidas | `m2`, `m3`, `kg`, `und`, `glb` |
| Metrado | Vacío en los títulos; número con punto decimal en las partidas | `125.50` |

Las columnas `CU` y `Parcial` que trae un CSV exportado se ignoran al importar.

## Reglas

1. **Título**: fila sin unidad ni metrado (`1,ESTRUCTURAS,,`). Agrupa lo que tiene su código como prefijo.
2. **Partida**: fila con unidad y metrado (`1.1.1,Cartel de obra,und,1`).
3. **Cada fila necesita a su título**: `2.3.1` exige que exista `2.3`, y `2.3` exige `2`.
4. **Códigos únicos**: no repitas un código en el archivo.
5. **Números**: `1250.50` o `"1,250.50"`; no uses símbolos de moneda ni de unidad dentro del metrado.
6. **Separador**: coma o punto y coma (Excel en español guarda con `;`); Metra detecta cuál es.
7. **Codificación**: UTF-8 (en Excel: *CSV UTF-8 (delimitado por comas)*), para conservar tildes y la ñ.

## Al importar en un presupuesto que ya tiene filas

| Opción | Qué hace |
|---|---|
| **Agregar al final** | Renumera el archivo después del último título: si el presupuesto llega a 3, el `1` del archivo pasa a `4`. |
| **Reemplazar todo** | Borra partidas, títulos, ACU y metrados del presupuesto y deja las del archivo. Los insumos y precios se conservan. Pide confirmación. |
| **Omitir existentes** | Agrega solo los códigos nuevos; lo que ya existe no se toca. |
| **Actualizar por código** | Crea los códigos nuevos y renombra los existentes; el metrado reemplaza la fila «Metrado» de cada partida. Falla si un código es título en un lado y partida en el otro. |

En un presupuesto vacío no pregunta: el archivo se importa tal cual.

## Ejemplo

```
Item,Partida,Unidad,Metrado
1,ESTRUCTURAS,,
1.1,MOVIMIENTO DE TIERRAS,,
1.1.1,Excavación de zanjas para cimientos,m3,38.5
1.1.2,Eliminación de material excedente D=5 km,m3,52.6
1.2,CONCRETO ARMADO,,
1.2.1,ZAPATAS,,
1.2.1.1,Concreto f'c=210 kg/cm2 en zapatas,m3,14.6
1.2.1.2,Acero fy=4200 kg/cm2 en zapatas,kg,620.4
2,ARQUITECTURA,,
2.1,"Tarrajeo de muros interiores, mezcla 1:5",m2,385.6
```

## Prompt para una IA (ChatGPT, Claude, etc.)

Copia todo el bloque y pega al final tu presupuesto, metrado o lista (texto, tabla de Excel o lo que extraigas de un PDF):

```
Convierte la información que pego al final en un CSV para importar partidas en un sistema de presupuestos de obra.

Formato exacto:
- Primera línea: Item,Partida,Unidad,Metrado
- Separador: coma. Decimales con punto, sin separador de miles, sin símbolos.
- Item: código jerárquico con puntos (1, 1.1, 1.1.1 ...). Cada nivel va del 1 al 99, sin ceros a la izquierda.
- Títulos y subtítulos: solo Item y Partida; Unidad y Metrado vacíos (ejemplo: 1,ESTRUCTURAS,,).
- Partidas: Item, Partida, Unidad y Metrado, todos llenos (ejemplo: 1.1.1,Excavación de zanjas,m3,38.5).
- Toda fila con código 2.3.1 debe tener antes su título 2.3, y este su título 2. Si la fuente no los trae, créalos con un nombre adecuado en MAYÚSCULAS.
- Ningún código se repite. Respeta el orden y la numeración de la fuente cuando la tenga.
- Si una descripción contiene comas o comillas, enciérrala entre comillas dobles y escribe cada comilla interna como "" (ejemplo: "Tubería PVC 4""").
- Unidades cortas y usuales: m, m2, m3, kg, und, glb, pto, mes, día, hh.
- Si una partida no tiene metrado en la fuente, pon 0. No inventes cantidades.
- No agregues columnas de precio, costo unitario ni parcial.

Responde solo con el CSV dentro de un bloque de código, sin explicaciones. Después del bloque, en una línea aparte, lista las filas donde tuviste que suponer algo (título creado, unidad deducida, metrado 0).

Información:
[PEGA AQUÍ]
```

Guarda la respuesta como `.csv` (en el Bloc de notas: *Guardar como* → codificación UTF-8) y usa **Importar CSV**.
