use super::parse::{check_state, github_checks, github_rollup, parse_pull};
use super::process::{no_such_pull, run_owned};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::{MergePull, PullChecks, ReviewLineComment};
use serde_json::{Value, json};
use tokio::process::Command;

use super::create::number_from_url;
use super::details::{
    DETAILS_PAGE_ROUNDS, DETAILS_PAGE_SIZE, DetailsOutcome, PageKind, PendingPage,
    classify_details, details_batch, details_query, graphql_reset, page_query, parse_details,
};
use super::merge::{
    check_head, head_changed, head_in, head_moved, head_precheck_needed, merge_args,
    strip_agent_credits,
};
use super::providers::github::{github_threads, parse_github_event};
use super::providers::gitlab::gitlab_conversation;
use super::review::review_payload;
use super::status::auth_accounts;
use super::*;
use orbyn_util::error::CoreError;

fn details_response() -> Value {
    json!({ "data": {
        "viewer": { "login": "Me" },
        "repository": {
            "p3": {
                "createdAt": "2026-01-02T03:04:05Z",
                "mergeable": "CONFLICTING",
                "reviewRequests": { "pageInfo": {"hasNextPage": false}, "nodes": [
                    { "requestedReviewer": { "__typename": "User", "login": "sam" } },
                    { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
                    { "requestedReviewer": { "__typename": "Bot" } },
                ] },
                "latestReviews": { "pageInfo": {"hasNextPage": false}, "nodes": [
                    { "author": null, "state": "APPROVED" },
                    { "author": { "login": "me" }, "state": "CHANGES_REQUESTED" },
                ] },
                "comments": { "totalCount": 2 },
                "reviews": { "totalCount": 2, "pageInfo": {"hasNextPage": false}, "nodes": [
                    { "comments": { "totalCount": 3 } },
                    { "comments": { "totalCount": 0 } },
                ] },
            },
            "p4": {
                "createdAt": "2026-02-02T00:00:00Z",
                "mergeable": "MERGEABLE",
                "reviewRequests": { "pageInfo": {"hasNextPage": false}, "nodes": [] },
                "latestReviews": { "pageInfo": {"hasNextPage": false}, "nodes": [] },
                "comments": { "totalCount": 0 },
                "reviews": { "totalCount": 0, "pageInfo": {"hasNextPage": false}, "nodes": [] },
            },
            "p5": null,
            "p6": { "comments": { "totalCount": 1 } },
        },
    } })
}

mod auth_isolation;
mod core_ops;
mod details;
mod details_pages;
mod identity;
mod parse_review;
mod revision;
mod routing;
