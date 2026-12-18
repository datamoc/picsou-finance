-- Mirrors PostgreSQL V177: whose name an account is in. A label only, no access and no weight.
CREATE TABLE account_holder (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL,
    member_id INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    CONSTRAINT uk_account_holder_account_member UNIQUE (account_id, member_id),
    CONSTRAINT account_holder_account_id_fkey FOREIGN KEY (account_id) REFERENCES account(id) ON DELETE CASCADE,
    CONSTRAINT account_holder_member_id_fkey FOREIGN KEY (member_id) REFERENCES family_member(id) ON DELETE CASCADE
);

CREATE INDEX idx_account_holder_member ON account_holder (member_id);
