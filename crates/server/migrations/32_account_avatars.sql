ALTER TABLE users ADD COLUMN gravatar_enabled INTEGER NOT NULL DEFAULT 0
    CHECK (gravatar_enabled IN (0, 1));

CREATE TRIGGER users_reset_gravatar_on_email_change
AFTER UPDATE OF email ON users
WHEN OLD.email IS NOT NEW.email AND NEW.gravatar_enabled = 1
BEGIN
    UPDATE users SET gravatar_enabled = 0 WHERE id = NEW.id;
END;
