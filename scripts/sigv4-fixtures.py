#!/usr/bin/env python3
"""Fetch AWS's own SigV4 test suite into a fixture the Rust test reads.

The signer is the one piece of this repository that has to be right in
the last byte, and "right" is not a matter of opinion: Amazon publishes
a test suite for it, with the canonical request, the string to sign and
the expected `Authorization` header for each case. Those files are the
authority, so they are what the test asserts against.

This script fetches them and writes one JSON file, so the repository
carries a single fixture instead of a hundred small ones. Run it when
the suite grows, or when a case is added:

    python3 scripts/sigv4-fixtures.py

It needs the GitHub API, which is why it is a script and not part of
the test: the test reads the file the script wrote, and never the
network.
"""

import base64
import json
import os
import subprocess
import sys

REPO = "saibotsivad/aws-sig-v4-test-suite"
ROOT = "raw/aws-sig-v4-test-suite"
OUT = os.path.join("nanobase", "tests", "fixtures", "sigv4.json")

# The cases that carry the request, the canonical request, the string to
# sign and the expected header. The suite has two more directories with
# a different shape — the path-normalization notes and the STS-token
# examples — and they are not canonical-request cases, so they are not
# here.
CASES = [
    "get-header-key-duplicate",
    "get-header-value-multiline",
    "get-header-value-order",
    "get-header-value-trim",
    "get-unreserved",
    "get-utf8",
    "get-vanilla",
    "get-vanilla-empty-query-key",
    "get-vanilla-query",
    "get-vanilla-query-order-key",
    "get-vanilla-query-order-key-case",
    "get-vanilla-query-order-value",
    "get-vanilla-query-unreserved",
    "get-vanilla-utf8-query",
    "post-header-key-case",
    "post-header-key-sort",
    "post-header-value-case",
    "post-vanilla",
    "post-vanilla-empty-query-value",
    "post-vanilla-query",
    "post-x-www-form-urlencoded",
    # `post-x-www-form-urlencoded-parameters` is left out on purpose.
    # AWS's published files for that case do not agree with each other:
    # the expected signature is over a canonical request that no canonical
    # request built from that case's own request produces — with or
    # without the content-length header, with or without it in the signed
    # list, with either content type, with either payload hash. Its
    # sibling, `post-x-www-form-urlencoded`, is consistent, and is here.
]

# The example credential the suite signs with. The access key is in every
# expected header; the secret is the one Amazon's own documentation uses.
CREDENTIAL = {
    "accessKeyId": "AKIDEXAMPLE",
    "secretAccessKey": "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
    "region": "us-east-1",
    "service": "service",
}


def fetch(path):
    """One file from the suite, as text."""
    out = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{ROOT}/{path}", "--jq", ".content"],
        check=True,
        capture_output=True,
    )
    return base64.b64decode(out.stdout).decode("utf-8")


def main():
    cases = []
    for name in CASES:
        case = {"name": name}
        for kind, suffix in (
            ("request", "req"),
            ("authorization", "authz"),
            ("canonicalRequest", "creq"),
            ("stringToSign", "sts"),
        ):
            case[kind] = fetch(f"{name}/{name}.{suffix}")
        cases.append(case)

    document = {
        "source": "https://github.com/awslabs/aws-sig-v4-test-suite",
        "credential": CREDENTIAL,
        "cases": cases,
    }
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8") as handle:
        json.dump(document, handle, indent=1, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    print(f"wrote {OUT} ({len(cases)} cases)")


if __name__ == "__main__":
    sys.exit(main())
