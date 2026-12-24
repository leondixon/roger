import { describe, expect, test } from 'bun:test';
import {
  formatCompactTaskModelLabel,
  formatTaskModelLabel,
  STAGE2_ORCHESTRATOR_NEON_MODEL
} from '../src/lib/models';
import {
  buildInitialPlanAnswers,
  canOfferOrchestratorNeonToggle,
  DEFAULT_USE_ORCHESTRATOR_NEON,
  formatPlanSubmission,
  getPlanQuestions,
  getSettledAnswerLabel,
  isPlanDecision,
  isQuestionStepValid,
  PLAN_OTHER_OPTION_ID,
  resolvePlanApprovalBuildModel
} from '../src/lib/orchestratorPlanCard';
import type {
  Attachment,
  IntegrationsModelsResponse,
  OrchDecisionQuestion
} from '../src/lib/types';

const SAMPLE_QUESTIONS: OrchDecisionQuestion[] = [
  {
    id: 'skip_threshold',
    prompt: 'When should a thread skip the Plan Card?',
    options: [
      {
        id: 'skip_trivial',
        label: 'Skip trivial 1-file fixes',
        description: 'Fast path for tiny fixes',
        recommended: true
      },
      {
        id: 'always',
        label: 'Always show a Plan Card',
        description: null,
        recommended: false
      }
    ],
    allow_custom: true
  },
  {
    id: 'badge',
    prompt: 'Should Plan Cards show a distinct PLAN badge?',
    options: [
      {
        id: 'distinct',
        label: 'Distinct PLAN badge',
        description: null,
        recommended: false
      },
      {
        id: 'same',
        label: 'Reuse DECISION badge',
        description: null,
        recommended: true
      }
    ],
    allow_custom: true
  }
];

describe('orchestratorPlanCard helpers', () => {
  test('detects plan vs standalone decision kinds safely', () => {
    expect(isPlanDecision({ kind: 'plan' })).toBe(true);
    expect(isPlanDecision({ kind: 'decision' })).toBe(false);
    expect(isPlanDecision({})).toBe(false);
    expect(isPlanDecision(null)).toBe(false);
  });

  test('extracts plan questions only for plan cards and drops blank prompts', () => {
    expect(
      getPlanQuestions({
        kind: 'decision',
        questions: SAMPLE_QUESTIONS
      })
    ).toEqual([]);

    const qs = getPlanQuestions({
      kind: 'plan',
      questions: [
        ...SAMPLE_QUESTIONS,
        { id: 'blank', prompt: '   ', options: [], allow_custom: true }
      ]
    });
    expect(qs).toHaveLength(2);
    expect(qs[0].id).toBe('skip_threshold');
  });

  test('initializes recommended option per question and falls back to custom when optionless', () => {
    const answers = buildInitialPlanAnswers([
      ...SAMPLE_QUESTIONS,
      { id: 'freeform', prompt: 'Any deployment notes?', options: [], allow_custom: true }
    ]);

    expect(answers.skip_threshold.optionId).toBe('skip_trivial');
    expect(answers.badge.optionId).toBe('same');
    expect(answers.freeform.optionId).toBe(PLAN_OTHER_OPTION_ID);
  });

  test('validates custom answers and computes settled answer labels', () => {
    const q = SAMPLE_QUESTIONS[0];
    expect(
      isQuestionStepValid(q, { optionId: 'skip_trivial', customText: '', note: '' })
    ).toBe(true);
    expect(
      isQuestionStepValid(q, { optionId: PLAN_OTHER_OPTION_ID, customText: '   ', note: '' })
    ).toBe(false);
    expect(
      isQuestionStepValid(q, {
        optionId: PLAN_OTHER_OPTION_ID,
        customText: 'Skip only doc edits',
        note: ''
      })
    ).toBe(true);

    expect(
      getSettledAnswerLabel(q, { optionId: 'always', customText: '', note: '' })
    ).toBe('Always show a Plan Card');
    expect(
      getSettledAnswerLabel(q, {
        optionId: PLAN_OTHER_OPTION_ID,
        customText: 'Skip only doc edits',
        note: ''
      })
    ).toBe('Skip only doc edits');
  });

  test('a custom answer made only of files is valid and listed under its decision', () => {
    const q = SAMPLE_QUESTIONS[0];
    const entry = { optionId: PLAN_OTHER_OPTION_ID, customText: ' ', note: '' };
    const file = { id: 'att-1', filename: 'att-1.png', original_name: 'shot.png' } as Attachment;

    expect(isQuestionStepValid(q, entry, [file])).toBe(true);
    expect(getSettledAnswerLabel(q, entry, [file])).toBe('See attached files');
    expect(
      formatPlanSubmission({
        action: 'approve',
        questions: [q],
        answers: { [q.id]: entry },
        discourse: '',
        filesByQuestionId: { [q.id]: [file] }
      })
    ).toBe(
      `Settled decisions:\n1. ${q.prompt}\n   Answer: See attached files\n   Files: shot.png (att-1.png)`
    );
  });

  test('formats settled decisions and discourse for approve and revise actions', () => {
    const answers = buildInitialPlanAnswers(SAMPLE_QUESTIONS);
    answers.skip_threshold.note = 'Except migrations';

    const approveText = formatPlanSubmission({
      action: 'approve',
      questions: SAMPLE_QUESTIONS,
      answers,
      discourse: 'Ship with unit tests.'
    });
    expect(approveText).toContain('Settled decisions:');
    expect(approveText).toContain('1. When should a thread skip the Plan Card?');
    expect(approveText).toContain('Answer: Skip trivial 1-file fixes');
    expect(approveText).toContain('Note: Except migrations');
    expect(approveText).toContain('Additional guidance:\nShip with unit tests.');

    const reviseText = formatPlanSubmission({
      action: 'revise',
      questions: SAMPLE_QUESTIONS,
      answers,
      discourse: 'Add a section on error handling.'
    });
    expect(reviseText).toContain('Requested plan revisions:\nAdd a section on error handling.');
  });

  test('offers Stage-2 Orchestrator (Neon) toggle only for eligible Plan Cards', () => {
    expect(
      canOfferOrchestratorNeonToggle({
        isPlan: true,
        currentTaskModel: 'gemini-4-neon-high',
        currentTaskAgentId: 'agy',
        antigravityAvailable: true
      })
    ).toBe(true);

    // Not shown on standalone mid-flight Decision Cards
    expect(
      canOfferOrchestratorNeonToggle({
        isPlan: false,
        currentTaskModel: 'gemini-4-neon-high',
        currentTaskAgentId: 'agy',
        antigravityAvailable: true
      })
    ).toBe(false);

    // Hidden when task is already running on target build model (default Orchestrator (Opus))
    expect(
      canOfferOrchestratorNeonToggle({
        isPlan: true,
        currentTaskModel: 'opus-orchestrator-high',
        currentTaskAgentId: 'claude',
        antigravityAvailable: true,
        claudeAvailable: true
      })
    ).toBe(false);

    // Hidden when target Orchestrator (Neon) provider (Antigravity) is unavailable
    expect(
      canOfferOrchestratorNeonToggle({
        isPlan: true,
        currentTaskModel: 'claude-opus-5-6-high',
        currentTaskAgentId: 'claude',
        antigravityAvailable: false,
        targetBuildModel: STAGE2_ORCHESTRATOR_NEON_MODEL,
        targetBuildAgentId: 'agy'
      })
    ).toBe(false);

    // Hidden when target Claude build provider is unavailable and task is on another agent
    expect(
      canOfferOrchestratorNeonToggle({
        isPlan: true,
        currentTaskModel: 'gemini-4-neon-high',
        currentTaskAgentId: 'agy',
        antigravityAvailable: true,
        targetBuildModel: 'sonnet-high',
        targetBuildAgentId: 'claude',
        claudeAvailable: false
      })
    ).toBe(false);
  });

  test('defaults Stage-2 Orchestrator (Neon) toggle ON and resolves build model override safely', () => {
    expect(DEFAULT_USE_ORCHESTRATOR_NEON).toBe(true);

    // Default (toggle on) switches eligible Plan approvals to Orchestrator (Opus)
    expect(
      resolvePlanApprovalBuildModel({
        isPlan: true,
        action: 'approve',
        useOrchestratorNeon: DEFAULT_USE_ORCHESTRATOR_NEON,
        currentTaskModel: 'opus-high'
      })
    ).toBe('opus-orchestrator-high');

    // Explicit Orchestrator (Neon) target override switches to Orchestrator (Neon)
    expect(
      resolvePlanApprovalBuildModel({
        isPlan: true,
        action: 'approve',
        useOrchestratorNeon: DEFAULT_USE_ORCHESTRATOR_NEON,
        currentTaskModel: 'gemini-4-neon-high',
        targetBuildModel: STAGE2_ORCHESTRATOR_NEON_MODEL
      })
    ).toBe(STAGE2_ORCHESTRATOR_NEON_MODEL);

    // Manually toggled off keeps Stage-1 model
    expect(
      resolvePlanApprovalBuildModel({
        isPlan: true,
        action: 'approve',
        useOrchestratorNeon: false,
        currentTaskModel: 'opus-high'
      })
    ).toBeUndefined();

    // Ineligible card (gated by canOfferOrchestratorNeonToggle) keeps Stage-1 model even when default is ON
    const ineligibleOffer = canOfferOrchestratorNeonToggle({
      isPlan: true,
      currentTaskModel: 'claude-opus-5-6-high',
      currentTaskAgentId: 'claude',
      antigravityAvailable: false,
      targetBuildModel: STAGE2_ORCHESTRATOR_NEON_MODEL,
      targetBuildAgentId: 'agy'
    });
    expect(ineligibleOffer).toBe(false);
    expect(
      resolvePlanApprovalBuildModel({
        isPlan: true,
        action: 'approve',
        useOrchestratorNeon: ineligibleOffer && DEFAULT_USE_ORCHESTRATOR_NEON,
        currentTaskModel: 'claude-opus-5-6-high',
        targetBuildModel: STAGE2_ORCHESTRATOR_NEON_MODEL
      })
    ).toBeUndefined();

    // Revising a Plan NEVER switches away from Stage-1 model
    expect(
      resolvePlanApprovalBuildModel({
        isPlan: true,
        action: 'revise',
        useOrchestratorNeon: true,
        currentTaskModel: 'opus-high'
      })
    ).toBeUndefined();

    // Already on target build model returns undefined (no redundant switch)
    expect(
      resolvePlanApprovalBuildModel({
        isPlan: true,
        action: 'approve',
        useOrchestratorNeon: true,
        currentTaskModel: 'opus-orchestrator-high'
      })
    ).toBeUndefined();
  });

  test('formats orchestrator task models cleanly with full effort labels for card headers', () => {
    const providerModels: IntegrationsModelsResponse = {
      antigravity: {
        available: true,
        source: 'acp',
        models: [
          { id: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)', provider: 'antigravity' },
          { id: 'gemini-pro-orchestrator-carbon', name: 'Gemini Pro Orchestrator (Carbon)', provider: 'antigravity' },
          { id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)', provider: 'antigravity' },
          { id: 'gemini-4-helium-xhigh', name: 'Gemini 4 Helium (XHigh)', provider: 'antigravity' }
        ]
      },
      claude_code: {
        available: true,
        source: 'cli',
        models: [
          { id: 'claude-opus-5-5-max', name: 'Claude Opus 5.5 (Max)', provider: 'claude' }
        ]
      }
    };

    expect(formatTaskModelLabel('gemini-pro-orchestrator-neon', providerModels)).toBe(
      'Orchestrator (Neon)'
    );
    expect(formatTaskModelLabel('gemini-pro-orchestrator-neon', null)).toBe('Orchestrator (Neon)');
    expect(formatTaskModelLabel('gemini-4-neon-high', null)).toBe('Gemini 4 Neon (High)');
    expect(formatTaskModelLabel('gemini-4-helium-xhigh', providerModels)).toBe(
      'Gemini 4 Helium (Extra High)'
    );
    expect(formatTaskModelLabel('gemini-4-helium-xhigh', null)).toBe(
      'Gemini 4 Helium (Extra High)'
    );
    expect(formatTaskModelLabel('claude-opus-5-5-max', providerModels)).toBe(
      'Claude Opus 5.5 (Maximum)'
    );
    expect(formatTaskModelLabel('gemini-4-helium-minimal', null)).toBe(
      'Gemini 4 Helium (Minimal)'
    );
    expect(formatTaskModelLabel('gemini-4-helium-medium', null)).toBe(
      'Gemini 4 Helium (Medium)'
    );
    expect(formatTaskModelLabel('', null)).toBe('');
  });

  test('formats full unabbreviated task model labels for the Threads dock without XHigh', () => {
    const providerModels: IntegrationsModelsResponse = {
      antigravity: {
        available: true,
        source: 'acp',
        models: [
          { id: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)', provider: 'antigravity' },
          { id: 'gemini-pro-orchestrator-carbon', name: 'Gemini Pro Orchestrator (Carbon)', provider: 'antigravity' },
          { id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)', provider: 'antigravity' },
          { id: 'gemini-4-helium-xhigh', name: 'Gemini 4 Helium (XHigh)', provider: 'antigravity' },
          { id: 'gemini-4-helium-medium', name: 'Gemini 4 Helium (Medium)', provider: 'antigravity' },
          { id: 'gemini-4-carbon-high', name: 'Gemini 4 Carbon (High)', provider: 'antigravity' }
        ]
      },
      claude_code: {
        available: true,
        source: 'cli',
        models: [
          { id: 'claude-opus-5-5-high', name: 'Claude Opus 5.5 (High)', provider: 'claude' }
        ]
      }
    };

    expect(formatCompactTaskModelLabel('gemini-4-neon-high', providerModels)).toEqual({
      label: 'Gemini 4 Neon (High)',
      fullLabel: 'Gemini 4 Neon (High)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('gemini-4-helium-xhigh', providerModels)).toEqual({
      label: 'Gemini 4 Helium (Extra High)',
      fullLabel: 'Gemini 4 Helium (Extra High)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('gemini-4-helium-medium', providerModels)).toEqual({
      label: 'Gemini 4 Helium (Medium)',
      fullLabel: 'Gemini 4 Helium (Medium)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('gemini-4-carbon-high', providerModels)).toEqual({
      label: 'Gemini 4 Carbon (High)',
      fullLabel: 'Gemini 4 Carbon (High)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('gemini-pro-orchestrator-neon', providerModels)).toEqual({
      label: 'Orchestrator (Neon)',
      fullLabel: 'Orchestrator (Neon)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('gemini-pro-orchestrator-neon', null)).toEqual({
      label: 'Orchestrator (Neon)',
      fullLabel: 'Orchestrator (Neon)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('gemini-pro-orchestrator-carbon', providerModels)).toEqual({
      label: 'Gemini Pro Orchestrator (Carbon)',
      fullLabel: 'Gemini Pro Orchestrator (Carbon)',
      brand: 'gemini'
    });
    expect(formatCompactTaskModelLabel('claude-opus-5-5-high', providerModels)).toEqual({
      label: 'Claude Opus 5.5 (High)',
      fullLabel: 'Claude Opus 5.5 (High)',
      brand: 'claude'
    });
    expect(formatCompactTaskModelLabel('claude-opus-5-6-high', null)).toEqual({
      label: 'Claude Opus 5.6 (High)',
      fullLabel: 'Claude Opus 5.6 (High)',
      brand: 'claude'
    });
    expect(formatCompactTaskModelLabel('opus-orchestrator-high', null)).toEqual({
      label: 'Opus + Sonnet',
      fullLabel: 'Claude Opus (High) leads, Claude Sonnet (High) writes',
      brand: 'claude'
    });
    expect(formatCompactTaskModelLabel('claude-sonnet-5-6-medium', null)).toEqual({
      label: 'Claude Sonnet 5.6 (Medium)',
      fullLabel: 'Claude Sonnet 5.6 (Medium)',
      brand: 'claude'
    });
    expect(formatCompactTaskModelLabel('sonnet', null)).toEqual({
      label: 'Claude Sonnet',
      fullLabel: 'Claude Sonnet',
      brand: 'claude'
    });
    expect(formatCompactTaskModelLabel('claude-sonnet', null)).toEqual({
      label: 'claude-sonnet',
      fullLabel: 'claude-sonnet',
      brand: 'claude'
    });
    expect(formatCompactTaskModelLabel('custom-agent-v2', null)).toEqual({
      label: 'custom-agent-v2',
      fullLabel: 'custom-agent-v2',
      brand: 'default'
    });
    expect(formatCompactTaskModelLabel('', providerModels)).toBeNull();
    expect(formatCompactTaskModelLabel(null, providerModels)).toBeNull();
    expect(formatCompactTaskModelLabel(undefined, providerModels)).toBeNull();

    // Explicitly assert no abbreviated XHigh/Orch/Med/Min/Max leak for known task model IDs.
    for (const id of [
      'gemini-4-helium-xhigh',
      'gemini-4-neon-xhigh',
      'gemini-4-helium-medium',
      'gemini-4-helium-minimal',
      'claude-opus-5-5-max',
      'gemini-pro-orchestrator-neon'
    ]) {
      const formatted = formatCompactTaskModelLabel(id, providerModels)!;
      expect(formatted.label).not.toMatch(/\bXHigh\b|\bOrch\b|\bMed\b|\bMin\b|\bMax\b/i);
      expect(formatted.fullLabel).not.toMatch(/\bXHigh\b|\bOrch\b|\bMed\b|\bMin\b|\bMax\b/i);
    }
  });
});
