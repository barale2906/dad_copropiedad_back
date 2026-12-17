-- Reversión de las importaciones de bienes privados (ADR 0026). Al aplicar una importación se
-- anota lo que creó; revertir borra exactamente eso, todo o nada, y solo si nada más lo usa.

ALTER TABLE importaciones
    ADD COLUMN revertida_en     TIMESTAMPTZ,
    ADD COLUMN revertida_por    UUID,
    ADD COLUMN motivo_reversion TEXT,
    DROP CONSTRAINT importaciones_estado_check,
    DROP CONSTRAINT importaciones_check1,
    ADD CONSTRAINT importaciones_estado_check
        CHECK (estado IN ('validada', 'con_errores', 'aplicada', 'revertida')),
    ADD CONSTRAINT importaciones_aplicada_check
        CHECK ((estado IN ('aplicada', 'revertida')) = (aplicada_en IS NOT NULL)),
    ADD CONSTRAINT importaciones_revertida_check
        CHECK ((estado = 'revertida') = (revertida_en IS NOT NULL));

CREATE TABLE importacion_registros (
    tenant_id      UUID NOT NULL REFERENCES entidades (id),
    importacion_id UUID NOT NULL,
    clase          TEXT NOT NULL CHECK (clase IN
                       ('agrupacion', 'bien_privado', 'persona', 'titularidad', 'cuadro')),
    registro_id    UUID NOT NULL,
    PRIMARY KEY (tenant_id, importacion_id, clase, registro_id),
    FOREIGN KEY (tenant_id, importacion_id) REFERENCES importaciones (tenant_id, id)
);
ALTER TABLE importacion_registros ENABLE ROW LEVEL SECURITY;
CREATE POLICY aislamiento_tenant ON importacion_registros
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON importacion_registros TO dad_app;

-- Qué impide revertir: filas ajenas a la importación que apuntan a lo que ella creó. Se recorren
-- las llaves foráneas del catálogo, así un módulo nuevo queda cubierto sin tocar esta función.
CREATE FUNCTION importacion_dependencias(p_importacion UUID)
RETURNS TABLE (concepto TEXT, cantidad BIGINT)
LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    v_tenant UUID := app_tenant_id();
    r        RECORD;
    v_ids    UUID[];
    v_total  BIGINT;
    v_propio TEXT;
BEGIN
    FOR r IN
        SELECT k.conrelid::regclass AS origen, t.relname::text AS tabla, a.attname AS columna,
               CASE k.confrelid
                   WHEN 'bienes_privados'::regclass THEN 'bien_privado'
                   WHEN 'personas'::regclass THEN 'persona'
                   WHEN 'agrupaciones'::regclass THEN 'agrupacion'
                   WHEN 'titularidades'::regclass THEN 'titularidad'
                   ELSE 'cuadro'
               END AS clase
        FROM pg_constraint k
        JOIN pg_class t ON t.oid = k.conrelid
        CROSS JOIN LATERAL unnest(k.conkey, k.confkey) AS u (hija, padre)
        JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = u.hija
        JOIN pg_attribute p ON p.attrelid = k.confrelid AND p.attnum = u.padre
        WHERE k.contype = 'f' AND k.conparentid = 0 AND p.attname = 'id'
          AND k.confrelid IN ('bienes_privados'::regclass, 'personas'::regclass,
                              'agrupaciones'::regclass, 'titularidades'::regclass,
                              'cuadros_coeficientes'::regclass)
    LOOP
        SELECT array_agg(g.registro_id) INTO v_ids FROM importacion_registros g
        WHERE g.tenant_id = v_tenant AND g.importacion_id = p_importacion AND g.clase = r.clase;
        CONTINUE WHEN v_ids IS NULL;

        -- Lo que la propia importación creó no cuenta como uso.
        v_propio := CASE r.tabla
            WHEN 'titularidades' THEN 'x.id'
            WHEN 'bienes_privados' THEN 'x.id'
            WHEN 'coeficientes_bien_privado' THEN 'x.cuadro_id'
        END;
        EXECUTE format('SELECT count(*) FROM %s x WHERE x.tenant_id = $1 AND x.%I = ANY ($2)',
                       r.origen, r.columna)
            || CASE WHEN v_propio IS NULL THEN '' ELSE format(
                   ' AND NOT EXISTS (SELECT 1 FROM importacion_registros g
                      WHERE g.tenant_id = $1 AND g.importacion_id = $3 AND g.registro_id = %s)',
                   v_propio) END
        INTO v_total USING v_tenant, v_ids, p_importacion;

        IF v_total > 0 THEN
            concepto := r.tabla;
            cantidad := v_total;
            RETURN NEXT;
        END IF;
    END LOOP;

    -- Lo que no se ve en una llave foránea.
    SELECT count(*) INTO v_total FROM cuadros_coeficientes c
    JOIN importacion_registros g ON g.tenant_id = c.tenant_id AND g.registro_id = c.id
    WHERE g.tenant_id = v_tenant AND g.importacion_id = p_importacion AND g.clase = 'cuadro'
      AND c.estado <> 'borrador';
    IF v_total > 0 THEN
        concepto := 'cuadro_activado';
        cantidad := v_total;
        RETURN NEXT;
    END IF;

    SELECT count(*) INTO v_total FROM personas p
    JOIN importacion_registros g ON g.tenant_id = p.tenant_id AND g.registro_id = p.id
    WHERE g.tenant_id = v_tenant AND g.importacion_id = p_importacion AND g.clase = 'persona'
      AND p.cuenta_id IS NOT NULL;
    IF v_total > 0 THEN
        concepto := 'personas_con_cuenta';
        cantidad := v_total;
        RETURN NEXT;
    END IF;
END
$$;

-- Devuelve `revertida`, `no_aplicada`, `sin_registro` (se cargó antes de anotar lo creado) o
-- `con_dependencias`. La importación queda bloqueada durante toda la operación.
CREATE FUNCTION revertir_importacion(
    p_importacion UUID, p_cuenta UUID, p_motivo TEXT, p_ahora TIMESTAMPTZ)
RETURNS TEXT
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    v_tenant UUID := app_tenant_id();
    v_estado TEXT;
    v_cuadros UUID[];
    v_titularidades UUID[];
    v_bienes UUID[];
    v_personas UUID[];
    v_agrupaciones UUID[];
BEGIN
    SELECT i.estado INTO v_estado FROM importaciones i
    WHERE i.tenant_id = v_tenant AND i.id = p_importacion AND i.tipo = 'bienes_privados'
    FOR UPDATE;
    IF v_estado IS DISTINCT FROM 'aplicada' THEN
        RETURN 'no_aplicada';
    END IF;

    SELECT array_agg(registro_id) FILTER (WHERE clase = 'cuadro'),
           array_agg(registro_id) FILTER (WHERE clase = 'titularidad'),
           array_agg(registro_id) FILTER (WHERE clase = 'bien_privado'),
           array_agg(registro_id) FILTER (WHERE clase = 'persona'),
           array_agg(registro_id) FILTER (WHERE clase = 'agrupacion')
    INTO v_cuadros, v_titularidades, v_bienes, v_personas, v_agrupaciones
    FROM importacion_registros
    WHERE tenant_id = v_tenant AND importacion_id = p_importacion;
    IF v_bienes IS NULL THEN
        RETURN 'sin_registro';
    END IF;

    -- Nadie activa el borrador mientras se revisa y se borra.
    PERFORM 1 FROM cuadros_coeficientes c
    WHERE c.tenant_id = v_tenant AND c.id = ANY (v_cuadros) FOR UPDATE;
    IF EXISTS (SELECT 1 FROM importacion_dependencias(p_importacion)) THEN
        RETURN 'con_dependencias';
    END IF;

    PERFORM tocar_credenciales_de_persona(t.tenant_id, t.persona_id, t.bien_privado_id)
    FROM titularidades t WHERE t.tenant_id = v_tenant AND t.id = ANY (v_titularidades);
    -- El rol de propietario derivado de esas titularidades termina; el historial se conserva.
    UPDATE asignaciones_rol SET vigente_hasta = greatest(p_ahora, vigente_desde)
    WHERE tenant_id = v_tenant AND origen = 'propiedad' AND origen_id = ANY (v_titularidades)
      AND (vigente_hasta IS NULL OR vigente_hasta > p_ahora);

    DELETE FROM coeficientes_bien_privado
    WHERE tenant_id = v_tenant AND cuadro_id = ANY (v_cuadros);
    DELETE FROM cuadros_coeficientes WHERE tenant_id = v_tenant AND id = ANY (v_cuadros);
    DELETE FROM titularidades WHERE tenant_id = v_tenant AND id = ANY (v_titularidades);
    DELETE FROM bienes_privados WHERE tenant_id = v_tenant AND id = ANY (v_bienes);
    DELETE FROM personas WHERE tenant_id = v_tenant AND id = ANY (v_personas);
    DELETE FROM agrupaciones WHERE tenant_id = v_tenant AND id = ANY (v_agrupaciones);

    UPDATE importaciones
    SET estado = 'revertida', revertida_en = p_ahora, revertida_por = p_cuenta,
        motivo_reversion = p_motivo
    WHERE tenant_id = v_tenant AND id = p_importacion;
    RETURN 'revertida';
END
$$;

REVOKE ALL ON FUNCTION importacion_dependencias(UUID) FROM PUBLIC;
REVOKE ALL ON FUNCTION revertir_importacion(UUID, UUID, TEXT, TIMESTAMPTZ) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION importacion_dependencias(UUID) TO dad_app;
GRANT EXECUTE ON FUNCTION revertir_importacion(UUID, UUID, TEXT, TIMESTAMPTZ) TO dad_app;
