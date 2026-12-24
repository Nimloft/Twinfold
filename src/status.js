'use strict';
// Whether a pair is healthy. No page access here, so scripts/status.test.mjs can test it.

/** The pair's schedule, drive or backup age has a problem. */
const needsAttention = (h) => !!(h && (h.overdue || h.problem || h.warnings?.length));

/** The last run was blocked, stopped or had errors. */
const lastRunFailed = (p) => !!p.last_run && !p.last_run.ok;

/** How many pairs Overview should flag. */
const countAttention = (pairs, health) => pairs.filter((p) => needsAttention(health[p.id]) || lastRunFailed(p)).length;
