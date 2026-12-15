-- Plan 20: editar los usuarios de una entidad. El nombre y el correo son de la cuenta (de la
-- plataforma), así que la entidad solo los toca con las funciones de abajo y la aplicación decide
-- según el uso que la cuenta tenga fuera de ella. El teléfono y el documento son de la persona de
-- la entidad y no necesitan función.

-- ¿La cuenta se usa fuera de la entidad de la transacción? Sin filas si no tiene un rol en ella
-- (una entidad no averigua nada de cuentas ajenas).
CREATE FUNCTION uso_externo_de_cuenta(p_cuenta UUID, p_ahora TIMESTAMPTZ)
RETURNS TABLE (en_otras_entidades BOOLEAN, de_plataforma BOOLEAN)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT
        EXISTS (SELECT 1 FROM asignaciones_rol a
                WHERE a.cuenta_id = p_cuenta AND a.tenant_id <> app_tenant_id()
                  AND (a.vigente_hasta IS NULL OR a.vigente_hasta > p_ahora))
        OR EXISTS (SELECT 1 FROM organizaciones_miembros m WHERE m.cuenta_id = p_cuenta),
        EXISTS (SELECT 1 FROM asignaciones_plataforma a
                WHERE a.cuenta_id = p_cuenta
                  AND (a.vigente_hasta IS NULL OR a.vigente_hasta > p_ahora))
    WHERE EXISTS (SELECT 1 FROM asignaciones_rol a
                  WHERE a.tenant_id = app_tenant_id() AND a.cuenta_id = p_cuenta)
$$;

-- Cambia el nombre y/o el correo (NULL = no cambiar) de una cuenta activa con un rol en la
-- entidad. El correo de quien ya definió su contraseña solo cambia con `p_con_contrasena` (lo pide
-- la aplicación cuando edita la plataforma), y nunca el de una cuenta de la plataforma. Al cambiar,
-- los códigos enviados al correo anterior dejan de servir. `editada`, `correo_ocupado` o
-- `no_aplica`.
CREATE FUNCTION editar_cuenta_de_entidad(
    p_cuenta UUID, p_nombre TEXT, p_correo TEXT, p_con_contrasena BOOLEAN, p_ahora TIMESTAMPTZ)
RETURNS TEXT
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    c RECORD;
    v_cambia_correo BOOLEAN;
BEGIN
    SELECT k.correo, k.hash_contrasena IS NULL AS pendiente INTO c
    FROM cuentas k
    WHERE k.id = p_cuenta AND k.estado = 'activa'
      AND EXISTS (SELECT 1 FROM asignaciones_rol a
                  WHERE a.tenant_id = app_tenant_id() AND a.cuenta_id = k.id)
    FOR UPDATE;
    IF NOT FOUND THEN
        RETURN 'no_aplica';
    END IF;
    v_cambia_correo := p_correo IS NOT NULL AND lower(p_correo) IS DISTINCT FROM c.correo;
    IF v_cambia_correo THEN
        IF NOT (c.pendiente OR p_con_contrasena) OR EXISTS (SELECT 1 FROM asignaciones_plataforma a
                                      WHERE a.cuenta_id = p_cuenta
                                        AND (a.vigente_hasta IS NULL
                                             OR a.vigente_hasta > p_ahora)) THEN
            RETURN 'no_aplica';
        END IF;
        IF EXISTS (SELECT 1 FROM cuentas k WHERE k.correo = lower(p_correo)) THEN
            RETURN 'correo_ocupado';
        END IF;
        UPDATE codigos_verificacion SET usado_en = p_ahora
        WHERE cuenta_id = p_cuenta AND usado_en IS NULL;
    END IF;
    UPDATE cuentas SET
        nombre_mostrar = COALESCE(p_nombre, nombre_mostrar),
        correo = CASE WHEN v_cambia_correo THEN lower(p_correo) ELSE correo END,
        correo_verificado_en = CASE WHEN v_cambia_correo THEN NULL ELSE correo_verificado_en END
    WHERE id = p_cuenta;
    RETURN 'editada';
END
$$;

DO $$
DECLARE
    f TEXT;
BEGIN
    FOREACH f IN ARRAY ARRAY[
        'uso_externo_de_cuenta(uuid, timestamptz)',
        'editar_cuenta_de_entidad(uuid, text, text, boolean, timestamptz)'
    ] LOOP
        EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC', f);
        EXECUTE format('GRANT EXECUTE ON FUNCTION %s TO dad_app', f);
    END LOOP;
END
$$;
