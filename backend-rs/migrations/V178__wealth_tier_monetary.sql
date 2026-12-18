-- A seventh wealth tier, MONETARY: money market funds and life-insurance euro funds, which V174
-- filed under BONDS. BONDS keeps the bond funds proper; the euro fund of a life-insurance or PER
-- contract now reads as monetary, capital-guaranteed and liquid rather than as a bond holding.
--
-- monetary_pct defaults to 0 so every saved profile still sums to 100 and keeps meaning what the
-- member chose. A member who never saved targets has no row and reads the shipped defaults, which
-- give MONETARY 10 % and BONDS 10 % (split from the 20 % V174 gave BONDS): the DEFAULT below
-- mirrors only the column's value for a row written without it, not that default.
--
-- V178: follows V177 (account holder).
ALTER TABLE member_allocation_profile
    ADD COLUMN monetary_pct NUMERIC(5, 2) NOT NULL DEFAULT 0,
    DROP CONSTRAINT ck_member_allocation_profile_sum,
    DROP CONSTRAINT ck_member_allocation_profile_pct,
    ADD CONSTRAINT ck_member_allocation_profile_sum
        CHECK (monetary_pct + bonds_pct + real_estate_pct + equity_pct + crypto_pct + alternative_pct = 100),
    ADD CONSTRAINT ck_member_allocation_profile_pct
        CHECK (monetary_pct >= 0 AND bonds_pct >= 0 AND real_estate_pct >= 0 AND equity_pct >= 0
           AND crypto_pct >= 0 AND alternative_pct >= 0);

ALTER TABLE holding_classification
    DROP CONSTRAINT ck_holding_classification_tier,
    ADD CONSTRAINT ck_holding_classification_tier CHECK (wealth_tier IS NULL OR wealth_tier IN
        ('SAFETY_NET', 'MONETARY', 'BONDS', 'REAL_ESTATE', 'EQUITY', 'CRYPTO', 'ALTERNATIVE'));

ALTER TABLE account_holding
    DROP CONSTRAINT ck_account_holding_provider_wealth_tier,
    ADD CONSTRAINT ck_account_holding_provider_wealth_tier CHECK (provider_wealth_tier IS NULL
        OR provider_wealth_tier IN ('SAFETY_NET', 'MONETARY', 'BONDS', 'REAL_ESTATE', 'EQUITY', 'CRYPTO', 'ALTERNATIVE'));
