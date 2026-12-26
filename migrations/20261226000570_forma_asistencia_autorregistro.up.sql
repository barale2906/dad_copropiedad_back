-- Cómo asistirá quien adelanta su registro a una asamblea mixta: en el salón o por videollamada.
-- Lo elige la persona; la mesa decide al aprobar (puede llegar de otra forma). En una presencial o
-- virtual lo fija la modalidad. NULL solo en los registros anteriores a esta migración.
ALTER TABLE autorregistros_asamblea
    ADD COLUMN asistencia TEXT CHECK (asistencia IN ('salon', 'videollamada'));
