DROP FUNCTION revertir_importacion(UUID, UUID, TEXT, TIMESTAMPTZ);
DROP FUNCTION importacion_dependencias(UUID);
DROP TABLE importacion_registros;

-- Lo revertido ya no existe: esas importaciones quedan como no aplicables.
UPDATE importaciones SET estado = 'con_errores', aplicada_en = NULL, revertida_en = NULL
WHERE estado = 'revertida';

ALTER TABLE importaciones
    DROP CONSTRAINT importaciones_revertida_check,
    DROP CONSTRAINT importaciones_aplicada_check,
    DROP CONSTRAINT importaciones_estado_check,
    ADD CONSTRAINT importaciones_estado_check
        CHECK (estado IN ('validada', 'con_errores', 'aplicada')),
    ADD CONSTRAINT importaciones_check1
        CHECK ((estado = 'aplicada') = (aplicada_en IS NOT NULL)),
    DROP COLUMN revertida_en,
    DROP COLUMN revertida_por,
    DROP COLUMN motivo_reversion;
