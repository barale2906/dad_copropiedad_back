-- Las importaciones del censo ya registradas impiden volver atrás: se quitan primero.
DELETE FROM importaciones WHERE tipo = 'censo';
ALTER TABLE importaciones DROP CONSTRAINT importaciones_tipo_check;
ALTER TABLE importaciones ADD CONSTRAINT importaciones_tipo_check
    CHECK (tipo IN ('bienes_privados', 'usuarios', 'empleados', 'novedades_nomina'));
