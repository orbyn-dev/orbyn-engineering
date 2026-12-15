use serde_json::{Value, json};

use super::*;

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

mod details;
mod routing;
