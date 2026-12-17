-- Centro de operación: seguimiento de las asambleas de todos los clientes. Cruza
-- copropiedades, así que solo responde en una transacción de plataforma y devuelve lo mínimo
-- para listarlas; la gestión se hace entrando a cada copropiedad.

CREATE FUNCTION asambleas_plataforma(
    p_texto TEXT, p_grupo TEXT, p_despues UUID, p_limite INTEGER)
RETURNS TABLE (
    id UUID, entidad_id UUID, entidad TEXT, zona_horaria TEXT, titulo TEXT, tipo TEXT,
    modalidad TEXT, convocatoria TEXT, estado TEXT, acta_estado TEXT,
    fecha_programada TIMESTAMPTZ)
LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    -- Las que vienen, de la más cercana a la más lejana; las demás, de la más reciente atrás.
    v_sentido INTEGER := CASE WHEN p_grupo = 'proximas' THEN 1 ELSE -1 END;
BEGIN
    IF NOT app_plataforma() THEN
        RAISE EXCEPTION 'asambleas_plataforma exige una transacción de plataforma';
    END IF;
    RETURN QUERY
    SELECT r.id, r.tenant_id, e.nombre, e.zona_horaria, r.titulo, r.tipo, r.modalidad,
           r.convocatoria, r.estado, r.acta_estado, r.fecha_programada
    FROM reuniones r
    JOIN entidades e ON e.id = r.tenant_id
    WHERE (p_texto IS NULL OR normalizar(e.nombre) LIKE normalizar(p_texto) ESCAPE '\')
      AND (p_grupo IS NULL OR r.estado = ANY (CASE p_grupo
               WHEN 'en_curso' THEN ARRAY['en_registro', 'instalada', 'suspendida']
               WHEN 'proximas' THEN ARRAY['borrador', 'convocada']
               ELSE ARRAY['cerrada', 'cancelada'] END))
      AND (p_despues IS NULL
           OR (v_sentido * extract(epoch FROM r.fecha_programada), r.id) >
              (SELECT v_sentido * extract(epoch FROM c.fecha_programada), c.id
               FROM reuniones c WHERE c.id = p_despues))
    ORDER BY v_sentido * extract(epoch FROM r.fecha_programada), r.id
    LIMIT p_limite;
END
$$;
REVOKE ALL ON FUNCTION asambleas_plataforma(text, text, uuid, integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION asambleas_plataforma(text, text, uuid, integer) TO dad_app;
