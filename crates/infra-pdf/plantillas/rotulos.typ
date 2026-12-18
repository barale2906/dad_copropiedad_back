// Hoja de rótulos genéricos (Code 128) para la mesa de registro: se imprimen en paquetes
// numerados y la mesa liga cada rótulo a un asistente en el momento. Cada número sale tantas
// veces como ejemplares se pidan (uno por pregunta votada en papel) y empieza en una línea
// nueva; cada celda lleva solo las barras y el código. Las celdas, las columnas
// y el ancho de las barras llegan calculados en `datos.json`.

#let d = json("datos.json")
#let modulo = d.modulo_mm * 1mm

#set document(title: "Rótulos — " + d.titulo)
#set page(paper: "us-letter", margin: 1cm)
#set text(font: "DejaVu Sans Mono", size: 9pt)

#let barras(m) = box(inset: (x: 10 * modulo))[
  #stack(dir: ltr, ..m.enumerate().map(((i, w)) => rect(
    width: w * modulo,
    height: 12mm,
    fill: if calc.even(i) { black } else { white },
    stroke: none,
  )))
]

#grid(
  columns: (1fr,) * d.por_fila,
  row-gutter: 5mm,
  column-gutter: 3mm,
  ..d.celdas.map(r => if r == none { [] } else {
    box(
      stroke: (paint: gray, thickness: 0.3pt, dash: "dashed"),
      inset: 2.5mm,
      width: 100%,
    )[
      #align(center)[
        #barras(r.modulos) \
        #text(d.texto_pt * 1pt, weight: "bold")[#r.codigo]
      ]
    ]
  })
)
