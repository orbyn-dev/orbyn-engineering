-- Migration 98: the Crew daily digest's device notification, claimed once per local day (KC10). The first window to claim a
-- day is given the digest and every later one, another window or a restart, is not. The table holds the local day number in
-- the offset the person saved and the time of the claim, nothing else, and touches no task, merge or background run.
CREATE TABLE crew_digest_claims (
    day INTEGER PRIMARY KEY,
    claimed_unix INTEGER NOT NULL
);
