-- La abstención deja de ser una opción que se vota: se calcula al cerrar la pregunta (habilitados
-- menos los que votaron por alguna opción). Se quita de las preguntas sí/no que aún no se abren;
-- las abiertas, cerradas y anuladas conservan sus opciones y sus votos tal como se registraron.
DELETE FROM opciones o
USING preguntas p
WHERE p.tenant_id = o.tenant_id
  AND p.id = o.pregunta_id
  AND p.tipo = 'si_no'
  AND p.estado = 'borrador'
  AND lower(o.texto) = 'abstención';
