# ADR 0026 · Reversión de las importaciones de bienes privados

- **Estado:** aceptada
- **Fecha:** 2026-12-14

## Contexto
Una carga masiva (ADR 0006) crea cientos de bienes, personas y titulares. Si el archivo estaba mal
(coeficientes redondeados, torre equivocada) no había cómo deshacerla: los bienes no se eliminan
desde la aplicación y volver a importar rechaza los códigos que ya existen.

## Decisión
- Al aplicar, `importacion_registros` anota lo creado: agrupaciones, bienes, personas nuevas,
  titularidades y el cuadro borrador.
- Revertir borra exactamente eso, **todo o nada**, con la función `revertir_importacion`
  (`SECURITY DEFINER`): `dad_app` sigue sin permiso para borrar titularidades, agrupaciones o
  cuadros.
- Se niega si algo más usa lo creado. `importacion_dependencias` recorre las llaves foráneas del
  catálogo (un módulo nuevo queda cubierto solo) y agrega lo que no se ve en ellas: el cuadro ya
  activado y las personas creadas que ya tienen cuenta.
- El rol de propietario derivado termina (`vigente_hasta`), no se borra. El archivo y la
  importación se conservan en estado `revertida`, con quién, cuándo y por qué; queda auditado.
- Usa el mismo permiso que la carga (`importaciones.ejecutar`).

## Consecuencias
- Las cargas aplicadas antes de esta decisión no tienen registro y no se pueden revertir
  (`sin_registro`).
- Los datos editados después de la carga se pierden al revertir: la revisión previa los cuenta.
- Solo cubre bienes privados; las importaciones de usuarios, empleados y novedades no.
