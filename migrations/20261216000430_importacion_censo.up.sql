-- Importación del censo: propietarios, residentes y persona principal de los bienes (ADR 0027).
ALTER TABLE importaciones DROP CONSTRAINT importaciones_tipo_check;
ALTER TABLE importaciones ADD CONSTRAINT importaciones_tipo_check
    CHECK (tipo IN ('bienes_privados', 'usuarios', 'empleados', 'novedades_nomina', 'censo'));
