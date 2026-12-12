# Negative controls: reconciliation

Each control breaks one rule in the source, runs the tests, and must make at least one fail. The tree is restored after
each, and checked. **Three complete runs, one for each candidate.**

## Run 3: the targeted-closure candidate

| | |
|---|---|
| **Run on** | `2b38c691560b35eb25894e9901ca314084428b19`, draft PR #318. Every count below comes from a run whose log shows that head |
| **Tests run** | C1–C36: `cargo test -p mbongo-node --bin mbongo-node -- forward producer listener resend`, 125 tests at this SHA. C38–C43, the C27/C30/C34 replacements, C17c and C27c add the filter `admission`, 135 tests. C37: `admission_pause_tests`, 2 tests. On Windows, Rust stable |
| **Count** | 52 distinct: the 41 of run 2, the 10 below for the targeted closure (C27b, C30b, C34b, C38–C43) and the combination C27c. Plus two repeats (C19, C28) that agree. 54 runs |
| **Result** | **44 caught runs**, 42 distinct. **8 invalid**: the 5 of run 2 and C27, C30, C34, whose text the closure replaced; each has a replacement among the caught. **2 not caught alone**: C17 (caught through C17c) and C27b (caught through C27c) |
| **Patches** | `controls/C27b.patch` … `controls/C43.patch`, each made by applying the control to the clean tree at this SHA, then `git diff --full-index` |

A first attempt at this run is **not counted**. Its C17c, C27c and C37 lines read the outputs of an earlier run at
another head, because the three builds were started without a toolchain and did not run. They were run again;
the rows below are the reruns, each with its own log at `2b38c691`.

### C27b, exactly

C27b removes the closure on a list change. No test fails, because the periodic check (every `list_poll`) still
closes the connection. C27c removes both, and three tests fail. As with C17: **at least one of the two is needed;
this does not show that each one is.** The periodic check is the one that also covers expiry and staleness (C41).

### The three that no longer apply

| Original | Replacement |
|---|---|
| C27 | C27b, and C27c in combination |
| C30 | C30b |
| C34 | C34b |

### Every run

| Control | Status | Invariant | Result on `2b38c691` | Failing tests |
|---|---|---|---|---|
| C1 | original | Only a certificate on the list is authorized; trust by the anchors alone is not enough | CAUGHT (113 passed, 12 failed) | `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_refused_connection_ends_after_its_answer`, `a_request_that_ends_after_a_withdrawal_is_refused`, `a_trusted_certificate_that_is_not_listed_is_not_authorized`, `a_refused_connection_keeps_its_pending_place`, `a_withdrawal_drops_a_connection_whose_request_never_ends`, `a_refused_connection_ends_by_the_handshake_time_from_its_acceptance`, `an_open_connection_does_not_outlive_the_withdrawal`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `a_withdrawal_closes_open_connections`, `the_list_is_read_for_each_connection`, `nothing_is_admitted_after_a_withdrawal_under_load` |
| C2 | original, superseded by C2b | An unreadable list accepts no one (the per-request read it patched is gone) | INVALID (0 places match) | none |
| C3 | original | The listener serves two methods only | CAUGHT (124 passed, 1 failed) | `an_authorized_node_reaches_two_methods_only` |
| C4 | original | A JSON array (batch) is refused | CAUGHT (124 passed, 1 failed) | `an_authorized_node_reaches_two_methods_only` |
| C5 | original, superseded by C5b | A submission through the listener is marked forwarded (one hop) | INVALID (0 places match) | none |
| C6 | original | TLS 1.2 is refused: TLS 1.3 only | CAUGHT (124 passed, 1 failed) | `a_certificate_that_does_not_verify_is_refused_in_the_handshake` |
| C7 | original | A node's own certificate dates are checked at start | CAUGHT (122 passed, 3 failed) | `a_certificate_about_to_expire_gives_a_notice`, `a_wrong_endpoint_file_is_refused`, `a_wrong_listener_file_is_refused` |
| C8 | original | A chain key is refused as a TLS key | CAUGHT (124 passed, 1 failed) | `a_chain_key_is_refused_as_a_connection_key` |
| C9 | original, superseded by C22 | Connections are bounded per source address before authorization | INVALID (0 places match) | none |
| C10 | original, superseded by C10b | A request has a time limit | INVALID (0 places match) | none |
| C11 | original | A lost answer is reported as an unknown outcome, never as not delivered | CAUGHT (119 passed, 6 failed) | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `wherever_the_connection_breaks_no_admission_is_denied` |
| C12 | original | A producer outside --dev keeps its ordinary RPC on loopback | CAUGHT (124 passed, 1 failed) | `a_producer_keeps_its_rpc_on_loopback_outside_dev` |
| C13 | original | A follower cannot open a forward listener | CAUGHT (124 passed, 1 failed) | `the_secure_route_and_the_listener_each_have_their_node` |
| C14 | original, superseded by C14b | New connections are rate limited before any cryptography | INVALID (the tests did not run: error[E0615]: attempted to take value of method `connections` on type `Limits`) | none |
| C15 | original | A PEM error never shows the library's words, which could hold key material | CAUGHT (124 passed, 1 failed) | `a_wrong_listener_file_is_refused` |
| C16 | original | Admission checks storage again once it holds the writer | CAUGHT (124 passed, 1 failed) | `a_resend_that_waits_for_its_own_block_is_told_that_it_is_included` |
| C17 | original | A refused connection ends after its one answer | NOT CAUGHT (125 passed, 0 failed) | none |
| C18 | original | Forwarding never logs the transaction | CAUGHT (1 passed, 2 failed) | `a_follower_takes_transactions_to_the_producer`, `a_follower_takes_transactions_to_the_producer_over_tls` |
| C19 | original | Each request is checked against the list once its body is complete | CAUGHT (122 passed, 3 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_list_not_read_in_time_accepts_no_one`, `a_request_that_ends_after_a_withdrawal_is_refused` |
| C20 | original | The listener gives no session tickets: no resumption | CAUGHT (123 passed, 2 failed) | `a_listener_file_gives_tls_without_early_data_or_resumption`, `a_session_is_never_resumed` |
| C21 | original | A broken answer is reported as an unknown outcome | CAUGHT (119 passed, 6 failed) | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `wherever_the_connection_breaks_no_admission_is_denied` |
| C22 | SEC-01 | 4 pending places per source | CAUGHT (121 passed, 4 failed) | `a_full_source_is_refused_before_anything_is_sent_and_then_recovers`, `a_refused_connection_keeps_its_pending_place`, `an_idle_source_does_not_stop_a_follower`, `one_source_has_four_pending_places` |
| C23 | SEC-01 | 48 pending places in all | CAUGHT (124 passed, 1 failed) | `a_full_pending_budget_spares_connected_followers` |
| C24 | SEC-01 | 8 established places per certificate | CAUGHT (123 passed, 2 failed) | `established_places_are_bounded_per_follower_and_in_all`, `one_follower_is_limited_after_its_handshake` |
| C25 | SEC-01 | 80 established places in all | CAUGHT (124 passed, 1 failed) | `established_places_are_bounded_per_follower_and_in_all` |
| C26 | SEC-01 | An idle connection ends at 60 s | CAUGHT (123 passed, 2 failed) | `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `an_idle_connection_ends_and_the_follower_reconnects` |
| C27 | SEC-01 | A withdrawal closes open connections | INVALID (0 places match) | none |
| C28 | SEC-01 | At its age a connection announces its end in its next answer, never closes under a request | CAUGHT (124 passed, 1 failed) | `a_connection_past_its_age_says_so_in_its_next_answer` |
| C29 | SEC-01 | A request past its time limit is dropped with no answer, never refused | CAUGHT (123 passed, 2 failed) | `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless` |
| C30 | SEC-01 | An unreadable list replaces the last good one: no one is accepted | INVALID (0 places match) | none |
| C31 | SEC-01 | A follower bounds its requests at once to the producer | CAUGHT (123 passed, 2 failed) | `a_follower_reuses_a_few_connections`, `one_transaction_sent_many_times_at_once_is_included_once` |
| C32 | SEC-01 | A refused connection keeps its pending place until it ends | CAUGHT (124 passed, 1 failed) | `a_refused_connection_keeps_its_pending_place` |
| C2b | replacement of C2 | An unreadable list accepts no one (snapshot code) | CAUGHT (122 passed, 3 failed) | `an_open_connection_does_not_outlive_the_withdrawal`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C10b | replacement of C10 | A request has a time limit (per-request limit) | CAUGHT (124 passed, 1 failed) | `an_unfinished_request_is_dropped` |
| C14b | replacement of C14 | New connections are rate limited before any cryptography | CAUGHT (123 passed, 2 failed) | `a_spent_rate_spares_connected_followers`, `new_connections_are_limited_by_rate` |
| C19 | original | Each request is checked against the list once its body is complete | CAUGHT (122 passed, 3 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_list_not_read_in_time_accepts_no_one`, `a_request_that_ends_after_a_withdrawal_is_refused` |
| C33 | review remediation, MB-309-02 | A request waiting for admission is stopped when its node is withdrawn | CAUGHT (124 passed, 1 failed) | `a_request_waiting_for_admission_is_stopped_by_a_withdrawal` |
| C34 | review remediation, MB-309-03 | A list not read for 1 s accepts no one | INVALID (0 places match) | none |
| C35 | review remediation, MB-309-02 | A certificate's dates are checked at each request | CAUGHT (123 passed, 2 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `an_idle_connection_ends_when_its_certificate_expires` |
| C36 | review remediation, MB-309-03 | A list or configuration file over 1 MiB is refused | CAUGHT (124 passed, 1 failed) | `a_list_past_one_mebibyte_is_refused` |
| C28 | SEC-01 | At its age a connection announces its end in its next answer, never closes under a request | CAUGHT (124 passed, 1 failed) | `a_connection_past_its_age_says_so_in_its_next_answer` |
| C5b | replacement of C5 | A submission through the listener is marked forwarded (dispatch moved into select) | CAUGHT (98 passed, 27 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_connection_past_its_age_says_so_in_its_next_answer`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_full_pending_budget_spares_connected_followers`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_listed_follower_forwards_whatever_its_certificate_is`, `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_connection_that_reaches_its_age_ends_between_requests`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `a_kept_connection_survives_nothing_but_a_restart_is_recovered`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `a_withdrawal_closes_open_connections`, `a_spent_rate_spares_connected_followers`, `an_idle_source_does_not_stop_a_follower`, `established_places_are_bounded_per_follower_and_in_all`, `an_idle_connection_ends_and_the_follower_reconnects`, `nothing_is_admitted_after_a_withdrawal_under_load`, `an_open_connection_does_not_outlive_the_withdrawal`, `one_follower_is_limited_after_its_handshake`, `requests_on_one_connection_are_answered_in_order`, `one_transaction_sent_many_times_at_once_is_included_once`, `new_connections_are_limited_by_rate`, `wherever_the_connection_breaks_no_admission_is_denied`, `the_forwarding_header_changes_nothing`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C39 | targeted closure, MB-309-03 | The read time and the list are published as one snapshot | CAUGHT (125 passed, 10 failed) | `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_read_is_published_as_one_snapshot`, `a_request_that_ends_after_a_withdrawal_is_refused`, `a_withdrawal_drops_a_connection_whose_request_never_ends`, `an_open_connection_does_not_outlive_the_withdrawal`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `a_withdrawal_closes_open_connections`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection`, `nothing_is_admitted_after_a_withdrawal_under_load` |
| C40 | targeted closure, MB-309-02 | A revoked connection is dropped after the close grace, not after its answers drain | CAUGHT (134 passed, 1 failed) | `a_withdrawal_drops_a_connection_whose_request_never_ends` |
| C41 | targeted closure, MB-309-02 | An open connection is checked periodically, so expiry and staleness close it | CAUGHT (134 passed, 1 failed) | `an_idle_connection_ends_when_its_certificate_expires` |
| C42 | targeted closure, MB-316-01 | A refused connection ends by the handshake time measured from its acceptance | CAUGHT (134 passed, 1 failed) | `a_refused_connection_ends_by_the_handshake_time_from_its_acceptance` |
| C43 | targeted closure, MB-316-01 | Every connection has a longest life | CAUGHT (134 passed, 1 failed) | `a_connection_ends_at_its_longest_life` |
| C27b | replacement of C27, targeted closure | A changed list closes the connections of a node no longer authorized (watch path alone; the periodic check also closes them) | NOT CAUGHT (135 passed, 0 failed) | none |
| C30b | replacement of C30, targeted closure | An unreadable list replaces the last good one in the snapshot: no one is accepted | CAUGHT (131 passed, 4 failed) | `a_read_is_published_as_one_snapshot`, `an_open_connection_does_not_outlive_the_withdrawal`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C34b | replacement of C34, targeted closure, MB-309-03 | A list not read for 1 s accepts no one (snapshot freshness) | CAUGHT (134 passed, 1 failed) | `a_list_not_read_in_time_accepts_no_one` |
| C38 | targeted closure, MB-316-01 | A write that makes no progress for the stall limit ends the connection | CAUGHT (134 passed, 1 failed) | `a_follower_that_does_not_read_its_answers_loses_its_connection` |
| C17c | combination of C17 with two others | A refused connection ends after its answer, by any of three safeguards (keep-alive off; Connection: close on refusal; the refusal path marked last) | CAUGHT (131 passed, 4 failed) | `a_refused_connection_ends_after_its_answer`, `a_list_not_read_in_time_accepts_no_one`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C27c | combination of C27b with the periodic check, targeted closure, MB-309-02 | A withdrawal closes open connections by the change or by the periodic check | CAUGHT (132 passed, 3 failed) | `a_withdrawal_drops_a_connection_whose_request_never_ends`, `an_idle_connection_ends_when_its_certificate_expires`, `a_withdrawal_closes_open_connections` |
| C37 | admission invariant, MB-309-02 | Admission pauses only at its two lock waits (source tripwire) | CAUGHT (1 passed, 1 failed) | `admission_pauses_only_at_its_locks` |

54 runs.

## Run 2: the final measurement candidate

| | |
|---|---|
| **Run on** | `21168ffb057c642cbda6131ba2605266af8de0bf`, PR #317 |
| **Applies to** | `a082d47b0aba698a96183fab4fffaf78976f8aa8`, PR #317 head, too. It differs in `forward_netns.rs` and `ci.yml` only, which no control patches or runs |
| **Count** | 41 distinct: the 40 below, and C37 for the admission invariant. Plus C17c and two repeats. 44 runs |
| **Result** | **35 caught**, **5 invalid** (each replaced, its replacement among the 35), **1 caught only in combination** (C17, through C17c) |

| Control | Status | Invariant | Result on `21168ffb` | Failing tests |
|---|---|---|---|---|
| C1 | original | Only a certificate on the list is authorized; trust by the anchors alone is not enough | CAUGHT (109 passed, 10 failed) | `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_refused_connection_ends_after_its_answer`, `a_request_that_ends_after_a_withdrawal_is_refused`, `a_trusted_certificate_that_is_not_listed_is_not_authorized`, `a_refused_connection_keeps_its_pending_place`, `an_open_connection_does_not_outlive_the_withdrawal`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `nothing_is_admitted_after_a_withdrawal_under_load`, `the_list_is_read_for_each_connection`, `a_withdrawal_closes_open_connections` |
| C2 | original, superseded by C2b | An unreadable list accepts no one (the per-request read it patched is gone) | INVALID (, 0 places match) | `` |
| C3 | original | The listener serves two methods only | CAUGHT (118 passed, 1 failed) | `an_authorized_node_reaches_two_methods_only` |
| C4 | original | A JSON array (batch) is refused | CAUGHT (118 passed, 1 failed) | `an_authorized_node_reaches_two_methods_only` |
| C5 | original, superseded by C5b | A submission through the listener is marked forwarded (one hop) | INVALID (, 0 places match) | `` |
| C6 | original | TLS 1.2 is refused: TLS 1.3 only | CAUGHT (118 passed, 1 failed) | `a_certificate_that_does_not_verify_is_refused_in_the_handshake` |
| C7 | original | A node's own certificate dates are checked at start | CAUGHT (116 passed, 3 failed) | `a_certificate_about_to_expire_gives_a_notice`, `a_wrong_endpoint_file_is_refused`, `a_wrong_listener_file_is_refused` |
| C8 | original | A chain key is refused as a TLS key | CAUGHT (118 passed, 1 failed) | `a_chain_key_is_refused_as_a_connection_key` |
| C9 | original, superseded by C22 | Connections are bounded per source address before authorization | INVALID (, 0 places match) | `` |
| C10 | original, superseded by C10b | A request has a time limit | INVALID (, 0 places match) | `` |
| C11 | original | A lost answer is reported as an unknown outcome, never as not delivered | CAUGHT (113 passed, 6 failed) | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `wherever_the_connection_breaks_no_admission_is_denied` |
| C12 | original | A producer outside --dev keeps its ordinary RPC on loopback | CAUGHT (118 passed, 1 failed) | `a_producer_keeps_its_rpc_on_loopback_outside_dev` |
| C13 | original | A follower cannot open a forward listener | CAUGHT (118 passed, 1 failed) | `the_secure_route_and_the_listener_each_have_their_node` |
| C14 | original, superseded by C14b | New connections are rate limited before any cryptography | INVALID (, the tests did not run: error[E0615]: attempted to take value of method `connections` on type `Limits`) | `` |
| C15 | original | A PEM error never shows the library's words, which could hold key material | CAUGHT (118 passed, 1 failed) | `a_wrong_listener_file_is_refused` |
| C16 | original | Admission checks storage again once it holds the writer | CAUGHT (118 passed, 1 failed) | `a_resend_that_waits_for_its_own_block_is_told_that_it_is_included` |
| C17 | original | A refused connection ends after its one answer | NOT CAUGHT (119 passed, 0 failed) | `` |
| C18 | original | Forwarding never logs the transaction | CAUGHT (1 passed, 2 failed) | `a_follower_takes_transactions_to_the_producer_over_tls`, `a_follower_takes_transactions_to_the_producer` |
| C19 | original | Each request is checked against the list once its body is complete | CAUGHT (116 passed, 3 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_list_not_read_in_time_accepts_no_one`, `a_request_that_ends_after_a_withdrawal_is_refused` |
| C20 | original | The listener gives no session tickets: no resumption | CAUGHT (117 passed, 2 failed) | `a_listener_file_gives_tls_without_early_data_or_resumption`, `a_session_is_never_resumed` |
| C21 | original | A broken answer is reported as an unknown outcome | CAUGHT (113 passed, 6 failed) | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `wherever_the_connection_breaks_no_admission_is_denied` |
| C22 | SEC-01 | 4 pending places per source | CAUGHT (115 passed, 4 failed) | `a_full_source_is_refused_before_anything_is_sent_and_then_recovers`, `a_refused_connection_keeps_its_pending_place`, `an_idle_source_does_not_stop_a_follower`, `one_source_has_four_pending_places` |
| C23 | SEC-01 | 48 pending places in all | CAUGHT (118 passed, 1 failed) | `a_full_pending_budget_spares_connected_followers` |
| C24 | SEC-01 | 8 established places per certificate | CAUGHT (117 passed, 2 failed) | `established_places_are_bounded_per_follower_and_in_all`, `one_follower_is_limited_after_its_handshake` |
| C25 | SEC-01 | 80 established places in all | CAUGHT (118 passed, 1 failed) | `established_places_are_bounded_per_follower_and_in_all` |
| C26 | SEC-01 | An idle connection ends at 60 s | CAUGHT (117 passed, 2 failed) | `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `an_idle_connection_ends_and_the_follower_reconnects` |
| C27 | SEC-01 | A withdrawal closes open connections | CAUGHT (118 passed, 1 failed) | `a_withdrawal_closes_open_connections` |
| C28 | SEC-01 | At its age a connection announces its end in its next answer, never closes under a request | CAUGHT (118 passed, 1 failed) | `a_connection_past_its_age_says_so_in_its_next_answer` |
| C29 | SEC-01 | A request past its time limit is dropped with no answer, never refused | CAUGHT (117 passed, 2 failed) | `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless` |
| C30 | SEC-01 | An unreadable list replaces the last good one: no one is accepted | CAUGHT (116 passed, 3 failed) | `an_open_connection_does_not_outlive_the_withdrawal`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C31 | SEC-01 | A follower bounds its requests at once to the producer | CAUGHT (117 passed, 2 failed) | `a_follower_reuses_a_few_connections`, `one_transaction_sent_many_times_at_once_is_included_once` |
| C32 | SEC-01 | A refused connection keeps its pending place until it ends | CAUGHT (118 passed, 1 failed) | `a_refused_connection_keeps_its_pending_place` |
| C2b | replacement of C2 | An unreadable list accepts no one (snapshot code) | CAUGHT (116 passed, 3 failed) | `an_open_connection_does_not_outlive_the_withdrawal`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C10b | replacement of C10 | A request has a time limit (per-request limit) | CAUGHT (118 passed, 1 failed) | `an_unfinished_request_is_dropped` |
| C14b | replacement of C14 | New connections are rate limited before any cryptography | CAUGHT (117 passed, 2 failed) | `a_spent_rate_spares_connected_followers`, `new_connections_are_limited_by_rate` |
| C19 | original | Each request is checked against the list once its body is complete | CAUGHT (116 passed, 3 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_list_not_read_in_time_accepts_no_one`, `a_request_that_ends_after_a_withdrawal_is_refused` |
| C33 | review remediation, MB-309-02 | A request waiting for admission is stopped when its node is withdrawn | CAUGHT (118 passed, 1 failed) | `a_request_waiting_for_admission_is_stopped_by_a_withdrawal` |
| C34 | review remediation, MB-309-03 | A list not read for 1 s accepts no one | CAUGHT (118 passed, 1 failed) | `a_list_not_read_in_time_accepts_no_one` |
| C35 | review remediation, MB-309-02 | A certificate's dates are checked at each request | CAUGHT (118 passed, 1 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next` |
| C36 | review remediation, MB-309-03 | A list or configuration file over 1 MiB is refused | CAUGHT (118 passed, 1 failed) | `a_list_past_one_mebibyte_is_refused` |
| C28 | SEC-01 | At its age a connection announces its end in its next answer, never closes under a request | CAUGHT (118 passed, 1 failed) | `a_connection_past_its_age_says_so_in_its_next_answer` |
| C5b | replacement of C5 | A submission through the listener is marked forwarded (dispatch moved into select) | CAUGHT (92 passed, 27 failed) | `a_connection_past_its_age_says_so_in_its_next_answer`, `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_full_pending_budget_spares_connected_followers`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_connection_that_reaches_its_age_ends_between_requests`, `a_listed_follower_forwards_whatever_its_certificate_is`, `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `a_kept_connection_survives_nothing_but_a_restart_is_recovered`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `a_withdrawal_closes_open_connections`, `a_spent_rate_spares_connected_followers`, `an_idle_source_does_not_stop_a_follower`, `established_places_are_bounded_per_follower_and_in_all`, `an_idle_connection_ends_and_the_follower_reconnects`, `an_open_connection_does_not_outlive_the_withdrawal`, `nothing_is_admitted_after_a_withdrawal_under_load`, `one_follower_is_limited_after_its_handshake`, `requests_on_one_connection_are_answered_in_order`, `one_transaction_sent_many_times_at_once_is_included_once`, `new_connections_are_limited_by_rate`, `wherever_the_connection_breaks_no_admission_is_denied`, `the_forwarding_header_changes_nothing`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C17c | combination of C17 with two others | A refused connection ends after its answer, by any of three safeguards (keep-alive off; Connection: close on refusal; the refusal path marked last) | CAUGHT (115 passed, 4 failed) | `a_refused_connection_ends_after_its_answer`, `a_list_not_read_in_time_accepts_no_one`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C37 | admission invariant, MB-309-02 | Admission pauses only at its two lock waits (source tripwire) | CAUGHT (1 passed, 1 failed) | `admission_pauses_only_at_its_locks` |

44 runs.

## Run 1: the pinned review candidate

| | |
|---|---|
| **Run on** | `4f70489b3289adc27a903c4ca050f250e6d1113d`, PR #317 |
| **Applies to** | The pinned review candidate `4f249bd99304c0fe6f9905e767abd24c9cb39e7d` too. The two differ in `.github/workflows/ci.yml` and `crates/mbongo-node/tests/forward_netns.rs` only, and no control patches or runs either |
| **Tests run** | `cargo test -p mbongo-node --bin mbongo-node -- forward producer listener resend`, on Windows, Rust stable |
| **Count** | 40 distinct controls: the 21 of the #309 package, 11 for SEC-01 (C22–C32), 4 replacements (C2b, C5b, C10b, C14b) and 4 for the review remediation (C33–C36). Plus C17c, a combination, and two repeats (C19, C28) that agree. 43 runs |
| **Result** | **34 caught**: 15 originals, 11 SEC-01, 4 replacements, 4 remediation. **5 invalid**: originals that no longer apply to this code, each with a replacement among the 34. **1 not caught alone**: C17; C17c, which combines it with two others, is caught |

## C17, exactly

C17 makes the producer keep a refused connection open (`keep_alive(true)` on the refusal path). No test fails, because
two other safeguards still close it: the refusal answer carries `Connection: close`, and the refusal path marks its
answer as the last. C17c removes all three together, and three tests fail, among them
`a_refused_connection_ends_after_its_answer`.

**This proves that at least one of the three is needed. It does not prove that each one is.** Any one of them alone
may be enough. Nothing here tells which.

## The five that no longer apply

C2, C5, C9, C10 and C14 patch text that SEC-01 or the remediation removed or moved: "0 places match", or a patch
that no longer compiles. **Such a result is invalid, not passed.** Each rule still exists elsewhere, and its
replacement is caught:

| Original | Replacement |
|---|---|
| C2 | C2b |
| C5 | C5b |
| C9 | C22 |
| C10 | C10b |
| C14 | C14b |

## Every run

| Control | Status | Invariant | Result on `4f70489b` | Failing tests |
|---|---|---|---|---|
| C1 | original | Only a certificate on the list is authorized; trust by the anchors alone is not enough | CAUGHT (109 passed, 10 failed) | `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_refused_connection_ends_after_its_answer`, `a_request_that_ends_after_a_withdrawal_is_refused`, `a_trusted_certificate_that_is_not_listed_is_not_authorized`, `a_refused_connection_keeps_its_pending_place`, `an_open_connection_does_not_outlive_the_withdrawal`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `nothing_is_admitted_after_a_withdrawal_under_load`, `the_list_is_read_for_each_connection`, `a_withdrawal_closes_open_connections` |
| C2 | original, superseded by C2b | An unreadable list accepts no one (the per-request read it patched is gone) | INVALID (, 0 places match) | `` |
| C3 | original | The listener serves two methods only | CAUGHT (118 passed, 1 failed) | `an_authorized_node_reaches_two_methods_only` |
| C4 | original | A JSON array (batch) is refused | CAUGHT (118 passed, 1 failed) | `an_authorized_node_reaches_two_methods_only` |
| C5 | original, superseded by C5b | A submission through the listener is marked forwarded (one hop) | INVALID (, 0 places match) | `` |
| C6 | original | TLS 1.2 is refused: TLS 1.3 only | CAUGHT (118 passed, 1 failed) | `a_certificate_that_does_not_verify_is_refused_in_the_handshake` |
| C7 | original | A node's own certificate dates are checked at start | CAUGHT (116 passed, 3 failed) | `a_certificate_about_to_expire_gives_a_notice`, `a_wrong_endpoint_file_is_refused`, `a_wrong_listener_file_is_refused` |
| C8 | original | A chain key is refused as a TLS key | CAUGHT (118 passed, 1 failed) | `a_chain_key_is_refused_as_a_connection_key` |
| C9 | original, superseded by C22 | Connections are bounded per source address before authorization | INVALID (, 0 places match) | `` |
| C10 | original, superseded by C10b | A request has a time limit | INVALID (, 0 places match) | `` |
| C11 | original | A lost answer is reported as an unknown outcome, never as not delivered | CAUGHT (113 passed, 6 failed) | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `wherever_the_connection_breaks_no_admission_is_denied` |
| C12 | original | A producer outside --dev keeps its ordinary RPC on loopback | CAUGHT (118 passed, 1 failed) | `a_producer_keeps_its_rpc_on_loopback_outside_dev` |
| C13 | original | A follower cannot open a forward listener | CAUGHT (118 passed, 1 failed) | `the_secure_route_and_the_listener_each_have_their_node` |
| C14 | original, superseded by C14b | New connections are rate limited before any cryptography | INVALID (, the tests did not run: error[E0615]: attempted to take value of method `connections` on type `Limits`) | `` |
| C15 | original | A PEM error never shows the library's words, which could hold key material | CAUGHT (118 passed, 1 failed) | `a_wrong_listener_file_is_refused` |
| C16 | original | Admission checks storage again once it holds the writer | CAUGHT (118 passed, 1 failed) | `a_resend_that_waits_for_its_own_block_is_told_that_it_is_included` |
| C17 | original | A refused connection ends after its one answer | NOT CAUGHT (119 passed, 0 failed) | `` |
| C18 | original | Forwarding never logs the transaction | CAUGHT (1 passed, 2 failed) | `a_follower_takes_transactions_to_the_producer_over_tls`, `a_follower_takes_transactions_to_the_producer` |
| C19 | original | Each request is checked against the list once its body is complete | CAUGHT (116 passed, 3 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_list_not_read_in_time_accepts_no_one`, `a_request_that_ends_after_a_withdrawal_is_refused` |
| C20 | original | The listener gives no session tickets: no resumption | CAUGHT (117 passed, 2 failed) | `a_listener_file_gives_tls_without_early_data_or_resumption`, `a_session_is_never_resumed` |
| C21 | original | A broken answer is reported as an unknown outcome | CAUGHT (113 passed, 6 failed) | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `wherever_the_connection_breaks_no_admission_is_denied` |
| C22 | SEC-01 | 4 pending places per source | CAUGHT (115 passed, 4 failed) | `a_full_source_is_refused_before_anything_is_sent_and_then_recovers`, `a_refused_connection_keeps_its_pending_place`, `an_idle_source_does_not_stop_a_follower`, `one_source_has_four_pending_places` |
| C23 | SEC-01 | 48 pending places in all | CAUGHT (118 passed, 1 failed) | `a_full_pending_budget_spares_connected_followers` |
| C24 | SEC-01 | 8 established places per certificate | CAUGHT (117 passed, 2 failed) | `established_places_are_bounded_per_follower_and_in_all`, `one_follower_is_limited_after_its_handshake` |
| C25 | SEC-01 | 80 established places in all | CAUGHT (118 passed, 1 failed) | `established_places_are_bounded_per_follower_and_in_all` |
| C26 | SEC-01 | An idle connection ends at 60 s | CAUGHT (117 passed, 2 failed) | `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `an_idle_connection_ends_and_the_follower_reconnects` |
| C27 | SEC-01 | A withdrawal closes open connections | CAUGHT (118 passed, 1 failed) | `a_withdrawal_closes_open_connections` |
| C28 | SEC-01 | At its age a connection announces its end in its next answer, never closes under a request | CAUGHT (118 passed, 1 failed) | `a_connection_past_its_age_says_so_in_its_next_answer` |
| C29 | SEC-01 | A request past its time limit is dropped with no answer, never refused | CAUGHT (117 passed, 2 failed) | `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless` |
| C30 | SEC-01 | An unreadable list replaces the last good one: no one is accepted | CAUGHT (116 passed, 3 failed) | `an_open_connection_does_not_outlive_the_withdrawal`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C31 | SEC-01 | A follower bounds its requests at once to the producer | CAUGHT (117 passed, 2 failed) | `a_follower_reuses_a_few_connections`, `one_transaction_sent_many_times_at_once_is_included_once` |
| C32 | SEC-01 | A refused connection keeps its pending place until it ends | CAUGHT (118 passed, 1 failed) | `a_refused_connection_keeps_its_pending_place` |
| C2b | replacement of C2 | An unreadable list accepts no one (snapshot code) | CAUGHT (116 passed, 3 failed) | `an_open_connection_does_not_outlive_the_withdrawal`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C10b | replacement of C10 | A request has a time limit (per-request limit) | CAUGHT (118 passed, 1 failed) | `an_unfinished_request_is_dropped` |
| C14b | replacement of C14 | New connections are rate limited before any cryptography | CAUGHT (117 passed, 2 failed) | `a_spent_rate_spares_connected_followers`, `new_connections_are_limited_by_rate` |
| C19 | original | Each request is checked against the list once its body is complete | CAUGHT (116 passed, 3 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_list_not_read_in_time_accepts_no_one`, `a_request_that_ends_after_a_withdrawal_is_refused` |
| C33 | review remediation, MB-309-02 | A request waiting for admission is stopped when its node is withdrawn | CAUGHT (118 passed, 1 failed) | `a_request_waiting_for_admission_is_stopped_by_a_withdrawal` |
| C34 | review remediation, MB-309-03 | A list not read for 1 s accepts no one | CAUGHT (118 passed, 1 failed) | `a_list_not_read_in_time_accepts_no_one` |
| C35 | review remediation, MB-309-02 | A certificate's dates are checked at each request | CAUGHT (118 passed, 1 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next` |
| C36 | review remediation, MB-309-03 | A list or configuration file over 1 MiB is refused | CAUGHT (118 passed, 1 failed) | `a_list_past_one_mebibyte_is_refused` |
| C28 | SEC-01 | At its age a connection announces its end in its next answer, never closes under a request | CAUGHT (118 passed, 1 failed) | `a_connection_past_its_age_says_so_in_its_next_answer` |
| C5b | replacement of C5 | A submission through the listener is marked forwarded (dispatch moved into select) | CAUGHT (92 passed, 27 failed) | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_connection_past_its_age_says_so_in_its_next_answer`, `a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered`, `a_full_pending_budget_spares_connected_followers`, `a_producer_that_dies_after_admission_leaves_an_unknown_outcome`, `a_listed_follower_forwards_whatever_its_certificate_is`, `a_connection_that_reaches_its_age_ends_between_requests`, `a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted`, `a_request_that_hangs_is_cut_and_its_outcome_is_unknown`, `a_kept_connection_survives_nothing_but_a_restart_is_recovered`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal`, `an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless`, `a_withdrawal_closes_open_connections`, `a_spent_rate_spares_connected_followers`, `an_idle_source_does_not_stop_a_follower`, `established_places_are_bounded_per_follower_and_in_all`, `an_idle_connection_ends_and_the_follower_reconnects`, `an_open_connection_does_not_outlive_the_withdrawal`, `nothing_is_admitted_after_a_withdrawal_under_load`, `one_follower_is_limited_after_its_handshake`, `requests_on_one_connection_are_answered_in_order`, `one_transaction_sent_many_times_at_once_is_included_once`, `new_connections_are_limited_by_rate`, `wherever_the_connection_breaks_no_admission_is_denied`, `the_forwarding_header_changes_nothing`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |
| C17c | combination of C17 with two others | A refused connection ends after its answer, by any of three safeguards (keep-alive off; Connection: close on refusal; the refusal path marked last) | CAUGHT (116 passed, 3 failed) | `a_refused_connection_ends_after_its_answer`, `the_list_is_followed_as_the_file_changes`, `the_list_is_read_for_each_connection` |

43 runs.
