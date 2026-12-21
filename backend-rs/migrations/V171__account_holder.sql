-- Whose name an account is in (several family members possible). A label only: it grants no
-- access and weighs no total, unlike account_ownership. No row means the owning member.
CREATE TABLE account_holder (
    id BIGSERIAL PRIMARY KEY,
    account_id BIGINT NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    member_id BIGINT NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT uk_account_holder_account_member UNIQUE (account_id, member_id)
);

CREATE INDEX idx_account_holder_member ON account_holder (member_id);
