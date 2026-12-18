DROP FUNCTION IF EXISTS nombre_de_cuenta_de_entidad(UUID);
ALTER TABLE asistentes
    DROP CONSTRAINT IF EXISTS ck_asistente_tardio_aprobado,
    DROP COLUMN IF EXISTS tardio_aprobado_por,
    DROP COLUMN IF EXISTS tardio_en;
ALTER TABLE reuniones
    DROP COLUMN IF EXISTS registro_cerrado_por,
    DROP COLUMN IF EXISTS registro_cerrado_en;
