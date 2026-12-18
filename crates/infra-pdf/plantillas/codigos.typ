// Hoja de códigos de registro para asambleas remotas y mixtas: una tarjeta por propietario con el
// código de cada uno de sus bienes, para recortar y entregar a quien no recibe el correo. El
// código es personal y vale solo en esta asamblea. Los datos llegan en `datos.json`
// (application::puertos::actas::HojaCodigos).

#let d = json("datos.json")

#set document(title: "Códigos de registro — " + d.reunion)
#set page(
  paper: "us-letter",
  margin: (x: 1.2cm, top: 1.9cm, bottom: 1.5cm),
  header: grid(
    columns: (1fr, auto),
    align: (left + top, right + top),
    text(9pt, weight: "bold", tracking: 0.08em)[DAD COPROPIEDAD],
    text(7pt, fill: gray)[#d.copropiedad — #d.reunion \ #d.fecha],
  ),
  footer: align(right, context text(8pt, fill: gray)[#counter(page).display("1 de 1", both: true)]),
)
#set text(font: "Libertinus Serif", size: 9.5pt, lang: "es")

#align(center)[#text(14pt)[*Códigos de registro*]]
#v(2mm)
#align(center)[#text(8pt, fill: gray)[Cada código es personal y vale solo en esta asamblea. No lo comparta.]]
#v(4mm)

#grid(
  columns: (1fr, 1fr),
  row-gutter: 4mm,
  column-gutter: 4mm,
  ..d.tarjetas.map(t => box(
    stroke: (paint: gray, thickness: 0.4pt, dash: "dashed"),
    inset: 3.5mm,
    width: 100%,
  )[
    #text(8pt, weight: "bold", tracking: 0.06em)[DAD COPROPIEDAD] #h(1fr) #text(8pt, fill: gray)[#d.copropiedad]
    #v(1mm)
    #text(8pt, fill: gray)[#d.reunion · #d.fecha]
    #v(2mm)
    #text(10.5pt, weight: "bold")[#t.propietario]
    #v(1.5mm)
    #table(
      columns: (1fr, auto),
      stroke: none,
      inset: (x: 0pt, y: 2pt),
      align: (left, right),
      ..t.bienes.map(b => (
        [Inmueble #b.bien],
        text(font: "DejaVu Sans Mono", size: 13pt, weight: "bold", tracking: 0.12em)[#b.codigo],
      )).flatten()
    )
    #if d.enlace != "" [
      #v(1.5mm)
      #text(7.5pt)[Regístrese en: #d.enlace]
    ]
  ]),
)
