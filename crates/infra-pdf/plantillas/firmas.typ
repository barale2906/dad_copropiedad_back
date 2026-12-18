// Planilla de firmas de asistencia a la asamblea: un renglón por bien privado del padrón, con
// espacio para que firme quien asiste (el propietario o su apoderado) y marque por qué medios
// autoriza recibir información (Ley 1581 de 2012). El texto de la autorización va al pie de
// todas las páginas: cada hoja firmada es su propia prueba. Los datos llegan en `datos.json`
// (application::puertos::actas::PlanillaFirmas).

#let d = json("datos.json")

#set document(title: "Planilla de firmas — " + d.reunion)
#set page(
  paper: "us-letter",
  flipped: true,
  margin: (x: 1.2cm, top: 1.9cm, bottom: 2.4cm),
  header: grid(
    columns: (1fr, auto),
    align: (left + top, right + top),
    text(9pt, weight: "bold", tracking: 0.08em)[DAD COPROPIEDAD],
    text(7pt, fill: gray)[#d.copropiedad — #d.reunion \ #d.fecha#if d.lugar != "" [ · #d.lugar]],
  ),
  footer: grid(
    columns: (1fr, auto),
    column-gutter: 1em,
    text(7.5pt)[*Autorización de envío de información.* Al marcar una casilla y firmar, autorizo a #d.copropiedad a enviarme información de la copropiedad (convocatorias, actas, comunicados y avisos) por los medios marcados, al teléfono, correo o dirección que tiene registrados o que anote aquí. Puedo consultar, corregir o revocar esta autorización ante la administración (Ley 1581 de 2012).],
    align(bottom, context text(8pt, fill: gray)[#counter(page).display("1 de 1", both: true)]),
  ),
)
#set text(font: "Libertinus Serif", size: 9pt, lang: "es")
#set table(stroke: 0.4pt + gray, inset: (x: 4pt, y: 10pt))

// Casilla dibujada: la fuente del documento no trae el carácter.
#let casilla(etiqueta) = [#box(width: 8pt, height: 8pt, stroke: 0.6pt, baseline: 1pt) #etiqueta]
#let medios = [#casilla[WhatsApp] #h(5pt) #casilla[Correo] \ #casilla[Otro: #box(width: 2.2cm, stroke: (bottom: 0.4pt))]]

#align(center)[
  #text(14pt)[*Planilla de firmas de asistencia*]
]

#table(
  columns: (auto, auto, 3fr, 2.4fr, auto, 2.4fr),
  align: horizon,
  table.header(
    [*Bien*], [*Coef. %*], [*Propietario o representante*], [*Asiste (si es apoderado)*],
    [*Autoriza recibir información por*], [*Firma*],
  ),
  ..d.filas.map(f => ([#f.bien], [#f.coeficiente], [#f.representante], [], medios, [])).flatten(),
)

#v(1em)
#text(8pt, fill: gray)[Generada el #d.generada · #d.filas.len() bienes privados]
