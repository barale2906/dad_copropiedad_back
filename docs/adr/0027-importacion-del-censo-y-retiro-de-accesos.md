# 0027 — Importación del censo y retiro de accesos al salir del censo

**Estado:** Aceptada (2026-12-15)

## Contexto
Los propietarios se podían cargar en masa solo junto con los bienes privados; residentes,
arrendatarios y la persona encargada de cada bien se registraban uno por uno. Además, al terminar
una residencia, transferir un bien o retirar un vehículo, las credenciales de acceso (tarjetas,
tags, placas, huellas) seguían activas.

## Decisión
- **Importación del censo** (`casos_uso::importacion_censo`, tipo `censo`): una fila por persona y
  bien privado **existente**, con `propietario`, `porcentaje`, `residente`, `calidad` y
  `principal`. Mismo flujo en dos pasos (vista previa → confirmar en una transacción).
- **Solo agrega.** No cambia titulares registrados (eso es una transferencia, con su soporte), no
  termina residencias y no reemplaza a la persona principal. A una persona existente solo se le
  completan teléfono, correo y tipo de documento vacíos. Cargar el mismo archivo dos veces no
  duplica nada.
- **Una persona principal por bien**: la marcada; si no hay ninguna marcada se conserva la actual,
  y un bien con una sola fila no necesita la marca. Si reside, es el responsable del censo; si es
  un propietario que no reside, es el representante del bien.
- **Salir del censo revoca el acceso.** Al terminar una residencia o transferir el bien se
  revocan las credenciales de la persona si no le queda ningún vínculo (otra residencia o
  titularidad); al retirar un vehículo, las del vehículo. Se **revocan** y no se suspenden: una
  suspendida sigue ocupando su huella e impediría volver a emitir esa tarjeta o placa. Las
  ventanas de acceso derivadas ya desaparecían solas; los triggers suben la versión para que los
  puentes sincronicen.
- En una transferencia, a quien deja de ser dueño se le termina también su residencia como
  propietario residente. Las residencias de arrendatarios y demás no se tocan.

### El código del bien como destino de las planillas (2026-12-16)
- **El código se asigna al crear el bien y no se vuelve a calcular.** Cambiar el número o la
  agrupación lo conserva; solo cambia si alguien escribe otro. Recalcularlo liberaba el anterior,
  que podía pasar a otro bien y hacer que una planilla vieja cargara datos en el equivocado.
- **Ubicar el bien de una fila** (`domain::importacion::destino`): con `codigo`, el que lo tiene
  (exacto; si no, sin distinguir mayúsculas), y `agrupacion` o `numero`, si vienen, deben ser los
  suyos; sin `codigo`, por la agrupación y el número registrados (sin agrupación, solo entre los
  bienes que no tienen). Nunca se arma un código con la nomenclatura ni se elige entre varios.

### Mascotas y vehículos (2026-12-16)
- Importaciones `mascotas` y `vehiculos` (una fila por cada uno), con el mismo flujo y la misma
  forma de ubicar el bien. Solo agregan: una mascota activa del mismo bien, especie y nombre no
  se repite; una placa vigente en otro bien es un error; sin placa se agregan los que falten del
  mismo tipo, marca y color.
- `documento_responsable`, si viene, debe ser de un propietario o residente **de ese bien**: exige
  haber cargado el censo y delata una fila que apunta al bien equivocado.

### Plantillas XLSX con los códigos
Las plantillas del censo, mascotas y vehículos son libros XLSX (`infra_planillas::GeneradorXlsx`,
`rust_xlsxwriter`): la hoja para llenar ofrece el código en una **lista desplegable** tomada de la
hoja «Códigos» de la copropiedad, y la agrupación y el número se llenan con fórmulas. Así una
plantilla descargada antes de un cambio de código o de número da error en vez de cargar en otro
bien. La hoja «Códigos» no lleva datos de personas. Se siguen aceptando CSV.

## Consecuencias
- La importación del censo **no se puede revertir** (la reversión del ADR 0026 es de bienes
  privados); se corrige desde el detalle de cada bien. Lo que el censo agregue a un bien cargado
  por planilla impide revertir esa carga, como cualquier otro uso.
- Las importaciones de mascotas y vehículos tampoco se revierten.
- Corregir un número mal escrito no cambia el código: si debe cambiar, se escribe el nuevo.
- Quien vuelve a un bien necesita que le emitan de nuevo su credencial.
