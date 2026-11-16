CREATE FUNCTION protect_journal_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.work_id <> OLD.work_id OR NEW.account <> OLD.account OR NEW.input_seq <> OLD.input_seq
        OR NEW.journal_seq <> OLD.journal_seq OR NEW.journal_hash <> OLD.journal_hash OR NEW.payload <> OLD.payload THEN
        RAISE EXCEPTION 'immutable canonical journal payload';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER immutable_journal_identity BEFORE UPDATE ON journal_work FOR EACH ROW EXECUTE FUNCTION protect_journal_identity();
CREATE TRIGGER immutable_journal_delete BEFORE DELETE ON journal_work FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE FUNCTION protect_outbox_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.outbox_id <> OLD.outbox_id OR NEW.account <> OLD.account OR NEW.input_seq <> OLD.input_seq
        OR NEW.topic <> OLD.topic OR NEW.payload <> OLD.payload THEN RAISE EXCEPTION 'immutable outbox payload'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER immutable_outbox_identity BEFORE UPDATE ON outbox FOR EACH ROW EXECUTE FUNCTION protect_outbox_identity();
CREATE TRIGGER immutable_outbox_delete BEFORE DELETE ON outbox FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
