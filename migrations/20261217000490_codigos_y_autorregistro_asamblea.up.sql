-- Registro de asistentes sin pasar por la mesa (asambleas remotas y mixtas).
--
-- `codigos_registro`: la clave corta de cada bien en cada asamblea (se genera al convocar). Se
-- guarda en claro a propósito: es una clave de 4 dígitos de un solo bien y una sola asamblea,
-- protegida por RLS y por el límite de intentos (tres fallos bloquean el bien 15 minutos); cifrarla
-- no añade protección y hay que poder reimprimirla.
--
-- `autorregistros_asamblea`: lo que la persona escribe en la página pública con el código. Queda
-- pendiente hasta que la mesa lo valide; recién entonces se crea el asistente.
CREATE TABLE codigos_registro (
    tenant_id         UUID        NOT NULL REFERENCES copropiedades (id),
    reunion_id        UUID        NOT NULL,
    bien_privado_id   UUID        NOT NULL,
    codigo            TEXT        NOT NULL CHECK (codigo ~ '^[0-9]{4,6}$'),
    intentos_fallidos INTEGER     NOT NULL DEFAULT 0 CHECK (intentos_fallidos >= 0),
    bloqueado_hasta   TIMESTAMPTZ,
    creado_en         TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (reunion_id, bien_privado_id),
    FOREIGN KEY (tenant_id, reunion_id) REFERENCES reuniones (tenant_id, id),
    FOREIGN KEY (tenant_id, bien_privado_id) REFERENCES bienes_privados (tenant_id, id)
);
ALTER TABLE codigos_registro ENABLE ROW LEVEL SECURITY;
CREATE POLICY aislamiento_tenant ON codigos_registro
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, DELETE ON codigos_registro TO dad_app;
GRANT UPDATE (codigo, intentos_fallidos, bloqueado_hasta) ON codigos_registro TO dad_app;
COMMENT ON COLUMN codigos_registro.codigo IS
    'dato_personal: clave de registro del bien en la asamblea; quien la tiene puede registrarse como su representante';

CREATE TABLE autorregistros_asamblea (
    id              UUID        PRIMARY KEY,
    tenant_id       UUID        NOT NULL REFERENCES copropiedades (id),
    reunion_id      UUID        NOT NULL,
    bien_privado_id UUID        NOT NULL,
    nombre          TEXT        NOT NULL,
    documento       TEXT        NOT NULL,
    telefono        TEXT        CHECK (telefono ~ '^[1-9][0-9]{7,14}$'),
    correo          TEXT,
    estado          TEXT        NOT NULL DEFAULT 'pendiente'
                                CHECK (estado IN ('pendiente', 'aprobado', 'rechazado')),
    creado_en       TIMESTAMPTZ NOT NULL DEFAULT now(),
    resuelto_en     TIMESTAMPTZ,
    resuelto_por    UUID,
    motivo          TEXT,
    asistente_id    UUID,
    -- Aviso por correo de que el registro quedó aprobado (una sola vez).
    notificado_en   TIMESTAMPTZ,
    CHECK (telefono IS NOT NULL OR correo IS NOT NULL),
    CHECK ((estado = 'pendiente') = (resuelto_en IS NULL)),
    CHECK (estado <> 'aprobado' OR asistente_id IS NOT NULL),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, reunion_id) REFERENCES reuniones (tenant_id, id),
    FOREIGN KEY (tenant_id, bien_privado_id) REFERENCES bienes_privados (tenant_id, id),
    FOREIGN KEY (tenant_id, asistente_id) REFERENCES asistentes (tenant_id, id)
);
-- Un bien tiene a lo sumo un autorregistro vivo (pendiente o aprobado); rechazarlo lo libera.
CREATE UNIQUE INDEX ux_autorregistro_vivo
    ON autorregistros_asamblea (reunion_id, bien_privado_id)
    WHERE estado IN ('pendiente', 'aprobado');
CREATE INDEX ix_autorregistros_reunion ON autorregistros_asamblea (tenant_id, reunion_id, estado);

ALTER TABLE autorregistros_asamblea ENABLE ROW LEVEL SECURITY;
CREATE POLICY aislamiento_tenant ON autorregistros_asamblea
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON autorregistros_asamblea TO dad_app;
GRANT UPDATE (estado, resuelto_en, resuelto_por, motivo, asistente_id, notificado_en)
    ON autorregistros_asamblea TO dad_app;

COMMENT ON COLUMN autorregistros_asamblea.nombre IS 'dato_personal: nombre que escribió quien se registra';
COMMENT ON COLUMN autorregistros_asamblea.documento IS 'dato_personal: documento que escribió quien se registra';
COMMENT ON COLUMN autorregistros_asamblea.telefono IS 'dato_personal: celular de quien se registra';
COMMENT ON COLUMN autorregistros_asamblea.correo IS 'dato_personal: correo de quien se registra';
COMMENT ON COLUMN autorregistros_asamblea.motivo IS 'dato_personal: motivo con que la mesa rechazó el registro';
