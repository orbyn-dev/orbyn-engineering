//! Account `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/account/approvals/{id}/approve",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/approvals/{id}/deny",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/confirm",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/confirm/cancel",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/later",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/seen",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/use-account",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/use-device",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "DELETE",
        "/api/account/devices/{id}",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/ended/seen",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/approval",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/cancel",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/digits",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/second-factor",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-out",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-out-everywhere",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/code",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/invite",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/resend",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/start",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sync/now",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sync/pause",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sync/resume",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
];
