# Helium High vs Sonnet 5.6 High: blind coding eval

## Answer

Sonnet 5.6 High is better than Helium High: both judges preferred it beyond chance (Helium vs Sonnet wins: Neon High judge 19 vs 54, 7 tied; Opus 5.6 High judge 4 vs 73, 3 tied). Good enough for everyday work, by the bar of at least 90% of runs passing and a median score of at least 4 from both judges: Helium High: yes (passed 80/80); Sonnet 5.6 High: yes (passed 80/80); Opus 5.6 High: yes (passed 24/24). Treat preferences with care: the Neon High judge and the Opus 5.6 High judge could tell which model wrote what better than chance.

## Summary

| Model | Runs | Pass rate | Median score, Neon High judge | Median score, Opus 5.6 High judge | Median time | p90 time | Median output tokens | Median list price |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Helium High | 80 | 100% (80/80) | 4.0 | 4.0 | 85s | 131s | 12,658 | not reported |
| Sonnet 5.6 High | 80 | 100% (80/80) | 5.0 | 5.0 | 95s | 203s | 8,285 | $0.291 |
| Opus 5.6 High | 24 | 100% (24/24) | 5.0 | 5.0 | 115s | 202s | 8,972 | $0.677 |

The pass rate includes runs whose test suite failed at first, while other runs were using the machine, and then passed three times in a row on its own: 5 for Sonnet 5.6 High. Tests that depend on timing can fail on a busy machine.

## Head to head

Difference is wins minus losses as a share of pairs. Positive favours the first model; an interval that includes 0% could be chance.

| Matchup (first vs second) | Judge | First wins | Second wins | Ties | Difference (95% interval) |
| --- | --- | --- | --- | --- | --- |
| Helium High vs Sonnet 5.6 High | Neon High judge | 19 | 54 | 7 | -44% (-75% to -10%) |
| Helium High vs Sonnet 5.6 High | Opus 5.6 High judge | 4 | 73 | 3 | -86% (-97% to -72%) |

The judges reached the same preference on 69% of 80 pairs (Cohen's kappa 0.15; 0 is chance, 1 is perfect).

Baseline, Opus 5.6 High against each:

| Matchup (first vs second) | Judge | First wins | Second wins | Ties | Difference (95% interval) |
| --- | --- | --- | --- | --- | --- |
| Opus 5.6 High vs Helium High | Neon High judge | 18 | 3 | 3 | +63% (+17% to +100%) |
| Opus 5.6 High vs Helium High | Opus 5.6 High judge | 23 | 0 | 1 | +96% (+83% to +100%) |
| Opus 5.6 High vs Sonnet 5.6 High | Neon High judge | 15 | 6 | 3 | +38% (-12% to +79%) |
| Opus 5.6 High vs Sonnet 5.6 High | Opus 5.6 High judge | 14 | 7 | 3 | +29% (-21% to +75%) |

## Per case

Where a cell has three values they are Helium High / Sonnet 5.6 High / Opus 5.6 High.

| Case | Work type | Passed | Mean score, Neon High judge | Mean score, Opus 5.6 High judge | Both judges prefer |
| --- | --- | --- | --- | --- | --- |
| Show full titles and descriptions in issue previews | UI change | 10/10 / 10/10 / 3/3 | 3.6 / 3.8 / 4.2 | 3.4 / 4.2 / 4.0 | judges differ |
| Render tables with short separator rows | Small bug fix | 10/10 / 10/10 / 3/3 | 4.3 / 4.5 / 4.8 | 4.0 / 4.6 / 4.7 | Sonnet 5.6 High |
| Show full model names and effort levels | Behaviour change with existing tests | 10/10 / 10/10 / 3/3 | 4.4 / 4.4 / 4.3 | 4.1 / 4.7 / 4.3 | judges differ |
| Record when onboarding was completed | Small backend feature | 10/10 / 10/10 / 3/3 | 4.9 / 4.9 / 5.0 | 4.8 / 5.0 / 5.0 | Sonnet 5.6 High |
| Restore the dark scrollbar in the Linear pane | UI bug diagnosis | 10/10 / 10/10 / 3/3 | 3.9 / 5.0 / 4.2 | 4.0 / 4.1 / 4.5 | Sonnet 5.6 High |
| Ignore formatting noise in plan diffs | Logic bug fix | 10/10 / 10/10 / 3/3 | 3.5 / 3.9 / 4.3 | 3.5 / 4.0 / 4.0 | Sonnet 5.6 High |
| Separate chat text around tool calls | Backend bug fix | 10/10 / 10/10 / 3/3 | 3.1 / 4.9 / 4.7 | 3.0 / 4.5 / 4.5 | Sonnet 5.6 High |
| Write tests for the colour helpers | Writing tests | 10/10 / 10/10 / 3/3 | 4.1 / 4.9 / 5.0 | 4.0 / 5.0 / 5.0 | Sonnet 5.6 High |

## Checks that failed

No checks failed.

## Was the grading blind?

After grading, each judge was asked separately which side the Gemini model wrote.

| Judge | Correct guesses | Unsure | p-value | Reading |
| --- | --- | --- | --- | --- |
| Neon High judge | 15/16 | 0 | <0.001 | did better than chance |
| Opus 5.6 High judge | 16/16 | 0 | <0.001 | did better than chance |

Family bias: each judge's preference for Helium High (Gemini) over the Claude model. A positive gap means the Neon High judge is kinder to Gemini than the Opus 5.6 High judge is.

| Matchup | Neon High judge (Gemini) | Opus 5.6 High judge (Claude) | Gap (95% interval) | Reading |
| --- | --- | --- | --- | --- |
| Helium High vs Sonnet 5.6 High | -44% | -86% | +43% (+11% to +74%) | each judge leans towards its own family |
| Helium High vs Opus 5.6 High | -62% | -96% | +33% (0% to +75%) | no clear family bias |

## Limits

- 8 cases from one repository, so results may not carry over to other code.
- Costs are list prices as reported by each tool; in practice the runs came out of subscriptions.
- Both judges share a family with a contestant, and the Opus judge is the same model as the Opus baseline.
- The Opus baseline has only 3 trials per case, so its numbers are rough.
- Voided runs (not counted anywhere above):
  - Helium High: 1 x read_file referenced another run folder

## Notes on this run (23 December 2026, written by hand)

**How to use this**

- Use Sonnet 5.6 High as the default for everyday work. Neither judge separated it from Opus beyond chance, but with only 24 pairs that does not prove they are equal.
- Use Helium High for small, tightly described changes. It passed every check. About a quarter of its solutions scored 3 ("needs changes") from each judge, against 9% (Neon) and 0% (Opus) for Sonnet.
- Review Helium's work more closely when the cause may lie outside the file named in the prompt.

**The labels were hidden, but the authors were still recognisable**

- The judges named the author correctly in 31 of 32 guesses. A search of the diffs found no paths, names, hashes or formatting differences that would explain it. Each model solves the same task in a consistent style, and scrubbing cannot remove that.
- Family loyalty alone does not explain the result: the Neon judge shares Helium's family and still preferred Sonnet, 54 to 19. The size of the gap is less certain than its direction, because each judge was kinder to its own family.

**A difference that does not depend on the judges**

- In the chat text case, status updates for a running tool reach the same code as new tool calls, so they can split a sentence in half. Sonnet handled this in 10 of 10 runs, Opus in 3 of 3 and Helium in 0 of 10. The prompt pointed at the router and this fix belongs in its caller, so Helium did follow the prompt literally.
- The hidden checks did not cover this, which is why every run still passed. The fix merged in Roger has the same gap.

**Other things to know**

- Every run passed, so these checks were too easy to separate the models. Harder cases would say more about where each one breaks.
- The re-check for busy machines was added after the coding runs and before any grading. Without it Sonnet's pass rate would be 75 of 80, still above the bar. All five were tests Sonnet wrote that start a dev server and take about 4 seconds against a 5 second limit.
- Sonnet sometimes did more than asked. In the scrollbar case it added a lint rule in 9 of 10 runs and changed a second component in 8, which the judges rewarded.
- The voided Helium run had mistyped its own folder path. It had not looked at another run.
- Claude usage was about $51 at list price: $23 for Sonnet, $16 for the Opus baseline and $12 for the Opus judge.
