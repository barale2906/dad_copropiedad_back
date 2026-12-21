-- Un rótulo solo de dígitos no distingue ceros a la izquierda: el impreso `0002` que lee la
-- pistola y el `2` que digita la mesa son el mismo rótulo (`domain::CodigoRotulo::new`). Los
-- que llevan prefijo (`R-0002`) se conservan tal cual.

-- Dos rótulos vigentes de una misma reunión que hoy solo se distinguen por los ceros (`2` y
-- `0002`) chocarían al normalizarse: queda el que se asignó primero y se libera el otro (la mesa
-- le entrega otro rótulo a esa persona). Su fila se conserva con la fecha de liberación.
WITH repetidos AS (
    SELECT id,
           row_number() OVER (
               PARTITION BY reunion_id, COALESCE(NULLIF(ltrim(codigo, '0'), ''), '0')
               ORDER BY asignado_en, id
           ) AS orden
    FROM rotulos
    WHERE codigo ~ '^[0-9]+$' AND liberado_en IS NULL
)
UPDATE rotulos r
   SET liberado_en = greatest(now(), r.asignado_en)
  FROM repetidos
 WHERE r.id = repetidos.id AND repetidos.orden > 1;

UPDATE rotulos
   SET codigo = COALESCE(NULLIF(ltrim(codigo, '0'), ''), '0')
 WHERE codigo ~ '^[0-9]+$'
   AND codigo <> COALESCE(NULLIF(ltrim(codigo, '0'), ''), '0');

-- La BD también lo exige: un código solo numérico nunca empieza por cero (salvo el `0`).
ALTER TABLE rotulos
    ADD CONSTRAINT ck_rotulo_numerico_sin_ceros CHECK (codigo !~ '^0[0-9]+$');
