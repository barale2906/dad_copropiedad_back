-- Cierre del registro y asistentes tardíos (plan de asambleas remotas, etapa 3).
--
-- Quien preside puede ordenar el cierre del registro: desde entonces nadie nuevo entra al
-- quórum. A quien llega tarde, la mesa con `asambleas.conducir` le abre el registro un momento
-- (en una sola operación) y queda marcado como tardío con la cuenta que lo aprobó.
ALTER TABLE reuniones
    ADD COLUMN registro_cerrado_en  TIMESTAMPTZ,
    ADD COLUMN registro_cerrado_por UUID;
COMMENT ON COLUMN reuniones.registro_cerrado_en IS
    'Desde cuándo el registro está cerrado (por orden de quien preside); NULL = abierto';

ALTER TABLE asistentes
    ADD COLUMN tardio_en           TIMESTAMPTZ,
    ADD COLUMN tardio_aprobado_por UUID,
    ADD CONSTRAINT ck_asistente_tardio_aprobado
        CHECK (tardio_aprobado_por IS NULL OR tardio_en IS NOT NULL);
COMMENT ON COLUMN asistentes.tardio_en IS
    'Cuándo se registró con el registro ya cerrado (asistente tardío); NULL = no es tardío';
COMMENT ON COLUMN asistentes.tardio_aprobado_por IS
    'Cuenta con asambleas.conducir que aprobó el registro tardío';

-- Nombre de una cuenta que tiene (o tuvo) un rol en la entidad de la transacción: la mesa muestra
-- quién aprobó un registro tardío sin leer cuentas desde el ámbito de la copropiedad.
CREATE FUNCTION nombre_de_cuenta_de_entidad(p_cuenta UUID)
RETURNS TEXT
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT k.nombre_mostrar
    FROM cuentas k
    WHERE k.id = p_cuenta
      AND EXISTS (SELECT 1 FROM asignaciones_rol a
                  WHERE a.tenant_id = app_tenant_id() AND a.cuenta_id = k.id)
$$;
REVOKE ALL ON FUNCTION nombre_de_cuenta_de_entidad(UUID) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION nombre_de_cuenta_de_entidad(UUID) TO dad_app;
