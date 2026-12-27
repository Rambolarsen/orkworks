# Privacy operations and incident response

Proposed operating procedure · 14 December 2026 · [#2177](https://github.com/Rambolarsen/orkworks/issues/2177).
The project owner initially leads requests, incident response and vendor review.
The legal operator and country remain undecided. No monitored private intake
channel has been designated. This document contains
only public instructions and fictional exercises. Keep real cases, names of
on-call staff, vendor agreements and evidence in restricted storage.

## Assign responsibility

| Role | Responsibility | Evidence required before relying on it |
| --- | --- | --- |
| Project operator | Decide roles and purposes, approve the notice and own controller decisions | Legal identity, jurisdiction, decision authority and escalation contacts |
| Request lead | Triage private intake and follow the [rights procedure](../docs/user/privacy-requests.md) | Monitored private channel, verified secure response route, access list and backup |
| Incident lead | Contain harm, maintain the timeline and coordinate notifications | Primary and alternate responder, after-hours escalation, controller and regulator routes |
| Vendor lead | Act on [recipient notices](recipient-assessment.md#act-on-vendor-notices-immediately) and quarterly reviews | Tested subscriptions, contract deadlines and authority to suspend transfers |
| Release owner | Tie claims to shipped configurations and retain the evidence | Signed build identifiers, test matrix and approval record |

The initial assignment does not establish the legal controller or appoint a
data protection officer. Record backup coverage and the release owner separately.
Before publishing a route, test receipt and reply with a synthetic reference,
verify only intended responders have access and exercise escalation when the
primary is unavailable. Check both directions for unwanted public forwarding.
Record the time, outcome and restricted evidence reference. A functioning
address alone does not demonstrate monitoring.

## Respond to a suspected breach

1. **Receive and contain.** Open a restricted case immediately. Record report
   time in UTC, route, reporter contact if needed and incident lead. Stop
   exposure, limit affected access or sends, revoke exposed credentials and
   preserve minimal evidence. Avoid copying a whole workspace. If the intake
   system is affected, switch to the verified alternate. Escalate to the backup
   immediately if the lead cannot respond.
2. **Establish scope and awareness.** Check loss, alteration, destruction,
   unauthorized access or disclosure and loss of availability. Identify
   affected systems, people, data categories, approximate counts of people
   and records, copies, recipients and countries. Document when each responsible
   party had reasonable certainty that personal data was compromised and why.
   Keep initial suspicion, awareness and later confirmation distinct. Do not
   wait for a full investigation to start the clock.
3. **Route by role.** A processor informs the relevant controller without
   undue delay after awareness, following any tighter contract deadline.
   Send the known facts securely, confirm receipt and provide updates.
   Escalate unanswered alerts via the backup channel. For independent
   controller purposes assess each duty separately. Escalate uncertain roles
   immediately while containment and timing continue.
4. **Assess harm.** Consider identifiability, sensitive content, vulnerable
   people, duration, reach, effective encryption and key exposure, misuse,
   financial or reputational harm and loss of access. Record likelihood and
   severity before and after mitigation. Reassess when facts change.
5. **Notify as controller.** Unless risk to people is unlikely, notify the
   competent supervisory authority without undue delay and where feasible
   within 72 hours of awareness, including weekends. Verify competence for
   the actual establishment and cross-border activity. Give the breach
   description, categories and approximate counts where possible, contact
   point, likely effects and measures taken or planned. Explain delay beyond
   72 hours. Provide missing information in phases without undue further delay.
6. **Warn affected people.** If high risk is likely, communicate directly
   without undue delay in clear language. Explain the incident, contact point,
   likely effects, mitigation and protective actions. Document any Article 34
   exception with evidence. If direct contact requires disproportionate effort,
   use an equally effective public or similar communication. A regulator
   notification alone does not inform affected people.
7. **Verify and close.** Recheck access and downstream copies, recovery,
   suppression after restore and recurrence controls. Record all breaches,
   including decisions against notification and their reasons. Retain the
   timeline, evidence references, decisions and approvers, dispatch times,
   receipts, follow-up dates, corrective owner and review or disposal trigger.
   Restrict access, remove unnecessary working copies, respect required holds
   and revisit the register, notice and risk assessment before resuming.

See [GDPR Articles 4, 33 and 34](https://eur-lex.europa.eu/eli/reg/2016/679/)
and [EDPB breach guidance](https://www.edpb.europa.eu/sme/assess-the-risks/data-breaches_en).

## Synthetic tabletop results

All times UTC. These are decision exercises. No real data, mailbox,
authority submission or external communication was used.

- **Public support attachment.** Rechecked the [existing exercise](https://github.com/Rambolarsen/orkworks/issues/2177#issuecomment-7229491540).
  Awareness on 27 November 2026 at 09:08, containment at 09:12 and initial
  draft at 10:26 give 4 and 78 minutes respectively. The 72-hour point was
  30 November at 09:08. Unknown readers prevented ruling out risk. Prepare
  authority notification immediately and reassess high risk as facts arrive.
  A draft alone provides no evidence of delivery.
- **Processor escalation over a weekend.** Simulated an exposed customer
  transcript containing identifiable financial details and active credentials.
  Processor awareness on Friday 11 December 2026 at 16:45, access restricted
  at 16:52, primary contact unavailable. The alternate controller contact
  received the simulated alert at 17:10, 25 minutes after processor awareness.
  Assuming first controller awareness at receipt, the 72-hour point is Monday
  14 December at 17:10. High risk is likely despite containment. Simulated
  initial authority report at 17:30 and direct warnings at 18:00 with credential
  rotation advice. Follow up with counts and evidence of revocation.
- **Low residual risk.** Simulated loss of a fully encrypted offline backup
  with verified separate, uncompromised keys and a tested accessible copy.
  On those assumptions risk is unlikely. Record the loss and rationale, with
  no authority or individual notice. Reopen immediately if keys may be exposed
  or availability changes.

The exercises cover decisions and elapsed time. Operational readiness still
requires backup coverage, tested private escalation and operator review.

## Before publishing

Use the [readiness dashboard](README.md#gdpr-release-readiness-dashboard)
to find open items. Reconcile the candidate scope and restricted records
before updating public references. A synthetic exercise alone cannot
verify an operational contact or a packaged build.

- Resolve all pending text in the [draft](notice-draft.md). Confirm operator
  and contact, applicable representative and DPO details, competent authority
  and private delivery. Document the controller or processor for each flow,
  legal basis, retention and international safeguards. Check indirect sources,
  required versus optional fields and consequences of withholding them,
  objections and any significant automated decisions under
  [Articles 12–14](https://eur-lex.europa.eu/eli/reg/2016/679/).
- **DPIA screening remains open.** Raw terminal history and inferred activity
  can expose third-party details or enable workplace monitoring. Assess scale,
  sensitivity, systematic evaluation, data combinations and effects on workers
  for the actual deployment. Record reasons and owner. Complete a DPIA before
  likely high-risk processing and assess prior consultation for unresolved high
  risk. Workplace monitoring and hosted processing require separate decisions.
- Reconcile [#2172](https://github.com/Rambolarsen/orkworks/issues/2172),
  [#2173](https://github.com/Rambolarsen/orkworks/issues/2173) and
  [#2176](https://github.com/Rambolarsen/orkworks/issues/2176) against
  fresh and upgraded signed macOS and Windows builds. Check retention,
  recovery, rights, disclosures and destinations. Verify an accessible
  knowledge refresh control and disabled-state trace. Repeat the [source
  control](../docs/user/taskmaster-knowledge.md) and [disabled network
  checks](../apps/desktop/tests/knowledgeUpdates.test.ts) on the packaged builds.
- Obtain operator approval for the dated notice, scope, exclusions and drill
  outcomes. Publish accessible links from both the site and desktop, verify
  the links in the named builds and record the version and sanitized evidence
  in [#2171](https://github.com/Rambolarsen/orkworks/issues/2171). Reassess
  changes before activation and retain previous versions.
