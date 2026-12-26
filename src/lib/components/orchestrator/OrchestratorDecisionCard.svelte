<script lang="ts">
  import { untrack, onDestroy, tick } from 'svelte';
  import {
    ArrowLeft,
    ArrowRight,
    ArrowUpRight,
    Check,
    ChevronDown,
    ChevronRight,
    Columns2,
    FileText,
    Flag,
    GitBranch,
    Layers,
    MessageSquare,
    Pencil,
    Save,
    Server,
    X
  } from 'lucide-svelte';
  import { api } from '../../api';
  import { describeBuild } from '../../buildCopy';
  import {
    planNoteDraftKey,
    planQuestionDraftKey,
    readyAttachments
  } from '../../composerAttachments';
  import {
    DEFAULT_STAGE2_BUILD_AGENT,
    DEFAULT_STAGE2_BUILD_MODEL,
    formatCompactTaskModelLabel,
    formatTaskModelLabel,
    isAntigravityProviderDetected,
    isClaudeProviderDetected
  } from '../../models';
  import { collectSuppressedArtifactIds, curateCardArtifacts } from '../../orchestratorArtifacts';
  import { assignedIssueKey, internalTicketId, isAutoFixTask } from '../../orchestratorAssignments';
  import { describeTaskLoopBadge } from '../../orchestratorThreadsHud';
  import { shouldShowCardHeaderTitle } from '../../orchestratorCardDeck';
  import {
    groupDecisionChatMessagesByScope,
    resolveSmartApplyAction,
    ROOT_DECISION_CHAT_SCOPE,
    type ParsedDecisionChatReply
  } from '../../orchestratorDecisionChat';
  import {
    anchorQuestionsToSections,
    buildPlanWalkthroughSteps,
    canOfferOrchestratorNeonToggle,
    extractSectionPreview,
    formatPlanSubmission,
    formatRevisePlanLabel,
    getPlanQuestions,
    getSettledAnswerLabel,
    isPlanDecision,
    isQuestionStepValid,
    needsRevisionComment,
    pickPrimaryPlanArtifact,
    planDocumentText,
    PLAN_OTHER_OPTION_ID,
    resolvePlanApprovalBuildModel,
    UNANCHORED_SECTION_ID,
    type PlanQuestionAnswerState
  } from '../../orchestratorPlanCard';
  import { activeLimitReason, usesLimitedProvider, withStandingInNote } from '../../providerLimits';
  import {
    diffPlanDocuments,
    findPlanRevisionContext,
    type PlanDiffSection
  } from '../../orchestratorPlanDiff';
  import {
    activePlanQuotes,
    createPlanDraft,
    findPlanSectionId,
    findPreviousPlanReplies,
    formatChangesWaiting,
    formatHeldPlanNote,
    markDecisionFilesSent,
    markDecisionNotesSent,
    openPlanReplies,
    planReplyPosition,
    planReplyState,
    routePlanSend,
    trackPlanQuote,
    unsentDecisionNotes,
    type PlanDraft,
    type PlanReplyState
  } from '../../orchestratorPlanReplies';
  import {
    activeEditCount,
    deriveSideChatTabTitle,
    firstEditSectionHeading,
    resolveEffectivePlanState,
    sideChatHighlightQuote,
    unmergedSideChatsForDecision
  } from '../../orchestratorPlanSideChats';
  import { store } from '../../stores/app.svelte';
  import { HoldRequest } from '../../stores/holdRequest.svelte';
  import {
    orchestratorStore,
    type OrchestratorInspectorTarget
  } from '../../stores/orchestrator.svelte';
  import { isThreadUnblocked, UPDATE_PLAN_REQUEST } from '../../threadBlocking';
  import type {
    Attachment,
    OrchArtifact,
    OrchDecision,
    OrchDecisionQuestion,
    OrchDecisionChatMessage,
    OrchPlanSideChat,
    OrchPlanSideChatEdit,
    OrchTask
  } from '../../types';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import { stripStatusRefs } from '../../markdown';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import { Badge, Button, Spinner, Switch } from '../ui';
  import AutonomyToggle from './AutonomyToggle.svelte';
  import DecisionChatPane from './DecisionChatPane.svelte';
  import HoldBar from './HoldBar.svelte';
  import InlineArtifactStage from './InlineArtifactStage.svelte';
  import LinearRelationsStrip from './LinearRelationsStrip.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import OrchestratorPlanDocument from './OrchestratorPlanDocument.svelte';
  import PlanReplyPane from './PlanReplyPane.svelte';
  import PlanSideChatPane from './PlanSideChatPane.svelte';
  import PlanTicketContext from './PlanTicketContext.svelte';
  import UnblockedStrip from './UnblockedStrip.svelte';
  import { provideFileThread } from './fileThread';

  interface Props {
    decision: OrchDecision;
    task?: OrchTask | null;
    artifacts?: OrchArtifact[];
    deckIndex?: number;
    deckTotal?: number;
    modKey?: string;
    onExpandArtifact?: (target: OrchestratorInspectorTarget) => void;
    onOpenAllArtifacts?: (taskId: string) => void;
    onFlagWrongModel?: (task: OrchTask) => void;
    onWideChange?: (wide: boolean) => void;
    onCompareWideChange?: (wide: boolean) => void;
  }

  let {
    decision,
    task = null,
    artifacts = [],
    deckIndex = 0,
    deckTotal = 1,
    modKey = '⌘',
    onExpandArtifact,
    onOpenAllArtifacts,
    onFlagWrongModel,
    onWideChange,
    onCompareWideChange
  }: Props = $props();

  provideFileThread(() => decision.task_id);

  const OTHER_OPTION_ID = PLAN_OTHER_OPTION_ID;
  const REPLY_STATE_LABELS: Record<PlanReplyState, string> = {
    working: 'Working',
    failed: 'Failed',
    ready: 'Change ready',
    answered: 'Answered',
    waiting: 'Waiting'
  };

  const draft = $derived(
    orchestratorStore.planDrafts[decision.id] ?? createPlanDraft(decision)
  );
  const selectedOptionId = $derived(draft.selectedOptionId);
  const noteDraft = $derived(draft.note);
  const stepIndex = $derived(draft.stepIndex);
  const visitedMaxStep = $derived(draft.visitedMaxStep);
  const planAnswers = $derived(draft.answers);
  const useOrchestratorNeon = $derived(draft.useOrchestratorNeon);

  let submitting = $state(false);
  const sorting = $derived(Boolean(orchestratorStore.planSorting[decision.id]));
  const hold = new HoldRequest(
    () => task,
    () => noteDraft
  );
  const busy = $derived(submitting || sorting || hold.busy);
  let busyAction = $state<'approve' | 'revise' | 'update' | 'dismiss' | null>(null);
  let cardBodyEl = $state<HTMLDivElement | null>(null);
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  let planDocRef = $state<ReturnType<typeof OrchestratorPlanDocument> | undefined>();
  let stepNoteRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();

  let excerptExpandedByQuestionId = $state<Record<string, boolean>>({});
  let pendingScrollSectionId = $state<string | null>(null);
  let returnToDecisionStep = $state<number | null>(null);
  let comparingPlan = $state(false);
  // Full-card inline Decision Chat state
  let decisionChatOpen = $state(false);
  let decisionChatByScope = $state<Record<string, OrchDecisionChatMessage[]>>({});
  let decisionChatLoading = $state(false);
  let appliedFeedbackByScope = $state<Record<string, string>>({});
  let flashOptionId = $state<string | null>(null);
  let flashTimer: ReturnType<typeof setTimeout> | null = null;
  let decisionChatRef = $state<ReturnType<typeof DecisionChatPane> | undefined>();
  let planReplyPaneRef = $state<ReturnType<typeof PlanReplyPane> | undefined>();
  let repliesScrollerEl = $state<HTMLDivElement | null>(null);
  let editingPlan = $state(false);
  let planDraft = $state('');
  let planEditSplit = $state(false);
  let savingPlan = $state(false);
  let viewingBasePlan = $state(false);
  let confirmUnmergedApprove = $state(false);
  let mergingAllSideChats = $state(false);

  const threadArtifacts = $derived(
    task ? (orchestratorStore.artifactsByTask[task.id] ?? []) : []
  );

  const taskDecisions = $derived(
    task ? orchestratorStore.decisions.filter((d) => d.task_id === task.id) : []
  );

  const curated = $derived(
    curateCardArtifacts({
      taskArtifacts: threadArtifacts,
      decisionArtifacts: artifacts,
      decisionId: decision.id
    })
  );

  const effectiveArtifacts = $derived(curated.visible);

  const isPlan = $derived(isPlanDecision(decision));
  const sideChats = $derived(
    isPlan ? orchestratorStore.sideChatsForDecision(decision.id) : []
  );
  const activeSideChatId = $derived(
    orchestratorStore.activeSideChatByDecision[decision.id] ?? null
  );
  const activeSideChat = $derived(
    sideChats.find((chat) => chat.id === activeSideChatId) ?? null
  );
  const sideChatOpen = $derived(
    isPlan &&
      Boolean(orchestratorStore.sideChatOpenByDecision[decision.id]) &&
      Boolean(activeSideChat)
  );
  const unmergedSideChats = $derived(
    isPlan ? unmergedSideChatsForDecision(orchestratorStore.planSideChats, decision.id) : []
  );
  const activeSideChatEditCount = $derived(activeEditCount(activeSideChat));

  const primaryPlanArtifact = $derived(
    isPlan ? pickPrimaryPlanArtifact(effectiveArtifacts) : null
  );
  const companionArtifacts = $derived(
    primaryPlanArtifact
      ? effectiveArtifacts.filter((a) => a.id !== primaryPlanArtifact.id)
      : effectiveArtifacts
  );
  const explainerStatus = $derived(
    isPlan ? (orchestratorStore.explainerStatusByDecision[decision.id] ?? null) : null
  );
  const hasExplainerVideo = $derived(
    companionArtifacts.some(
      (art) => art.kind === 'video' || art.metadata?.ref === 'plan-explainer'
    )
  );
  const showExplainerInStage = $derived(
    Boolean(
      isPlan &&
        !hasExplainerVideo &&
        explainerStatus &&
        explainerStatus.status !== 'ready'
    )
  );
  const showPlanInlineStage = $derived(
    companionArtifacts.length > 0 || showExplainerInStage
  );
  const showEffectiveInlineStage = $derived(
    effectiveArtifacts.length > 0 || showExplainerInStage
  );
  const currentPlanMarkdown = $derived(
    planDocumentText(primaryPlanArtifact, orchestratorStore.loadedPlanText)
  );
  const effectivePlanState = $derived(
    resolveEffectivePlanState({
      canonicalMarkdown: currentPlanMarkdown,
      canonicalQuestions: decision?.questions ?? [],
      sideChatOpen,
      activeSideChat,
      viewingBasePlan
    })
  );
  const effectivePlanMarkdown = $derived(effectivePlanState.markdown);
  const planQuestions = $derived(
    getPlanQuestions({ ...decision, questions: effectivePlanState.questions })
  );
  const hasSubDecisions = $derived(isPlan && planQuestions.length > 0);
  const planRevision = $derived(
    primaryPlanArtifact
      ? findPlanRevisionContext(threadArtifacts, primaryPlanArtifact, taskDecisions)
      : null
  );
  const previousPlanMarkdown = $derived.by(() => {
    const prev = planRevision?.previous ?? null;
    if (!prev) return null;
    if (prev.content && prev.content.trim().length > 0) return prev.content;
    return orchestratorStore.loadedPlanText[prev.id] ?? null;
  });
  const isDocumentFirstPlan = $derived(
    isPlan &&
      Boolean(
        primaryPlanArtifact &&
          (currentPlanMarkdown.trim().length > 0 || effectivePlanMarkdown.trim().length > 0)
      )
  );
  const displayPlanVersion = $derived(
    Math.max(planRevision?.version ?? 1, primaryPlanArtifact?.version ?? 1)
  );
  const planDraftDirty = $derived(editingPlan && planDraft !== currentPlanMarkdown);

  function startPlanEdit() {
    orchestratorStore.closePlanSideChat(decision.id);
    planDraft = currentPlanMarkdown;
    planEditSplit = false;
    editingPlan = true;
  }

  function cancelPlanEdit() {
    editingPlan = false;
    planDraft = '';
    planEditSplit = false;
  }

  async function savePlanEdit() {
    const art = primaryPlanArtifact;
    if (!art || savingPlan || !planDraftDirty) return;
    savingPlan = true;
    try {
      const res = await orchestratorStore.updateArtifact(art.id, {
        content: planDraft,
        summary: 'Edited plan inline'
      });
      orchestratorStore.loadedPlanText[art.id] = res.artifact.content ?? planDraft;
      editingPlan = false;
      planEditSplit = false;
      store.showToast(
        res.file_synced
          ? `Saved plan v${res.artifact.version ?? 1} & synced file`
          : `Saved plan v${res.artifact.version ?? 1}`,
        { variant: 'success' }
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to save plan');
    } finally {
      savingPlan = false;
    }
  }

  // Parsed & diffed Plan sections + question-to-section anchoring (available across all steps)
  const docDiff = $derived(
    isDocumentFirstPlan
      ? diffPlanDocuments(previousPlanMarkdown, effectivePlanMarkdown, {
          headerTitle: decision.title
        })
      : null
  );
  const liveSections = $derived(
    docDiff ? docDiff.sections.filter((s) => s.status !== 'removed') : []
  );
  const questionSectionMap = $derived(
    anchorQuestionsToSections(
      liveSections.map((s) => ({ id: s.id, heading: s.heading, body: s.rawBody })),
      planQuestions
    )
  );
  const sectionById = $derived(new Map<string, PlanDiffSection>(liveSections.map((s) => [s.id, s])));
  const sectionHeadingsByQuestionId = $derived.by(() => {
    const out: Record<string, string> = {};
    for (const q of planQuestions) {
      const secId = questionSectionMap[q.id];
      const sec = secId ? sectionById.get(secId) : undefined;
      if (sec) out[q.id] = sec.heading;
    }
    return out;
  });

  // Ordered walkthrough steps (`Plan → Decision 1..N → Approve` or `Decision 1..N → Approve`)
  const walkthroughSteps = $derived(
    isPlan
      ? buildPlanWalkthroughSteps({
          hasPlanDocument: isDocumentFirstPlan,
          questions: planQuestions
        })
      : []
  );
  const hasStepper = $derived(walkthroughSteps.length > 0);
  const safeStepIndex = $derived(
    hasStepper ? Math.max(0, Math.min(walkthroughSteps.length - 1, stepIndex)) : 0
  );
  const activeStep = $derived(hasStepper ? (walkthroughSteps[safeStepIndex] ?? null) : null);
  const activeQuestion = $derived(activeStep?.kind === 'decision' ? activeStep.question : null);
  const activeQuestionIndex = $derived(
    activeStep?.kind === 'decision' ? activeStep.questionIndex : -1
  );
  const isPlanReadStep = $derived(
    activeStep?.kind === 'plan' || (isDocumentFirstPlan && !hasStepper)
  );
  const planSuppressedArtifactIds = $derived(
    isPlanReadStep && primaryPlanArtifact
      ? collectSuppressedArtifactIds(primaryPlanArtifact, threadArtifacts)
      : null
  );
  const isApproveStep = $derived(activeStep?.kind === 'approve');
  // A decision step has its own note field, so the card note is out of sight there.
  const holding = $derived(hold.active && !activeQuestion);
  const isLastDecisionStep = $derived(
    activeStep?.kind === 'decision' && activeQuestionIndex === planQuestions.length - 1
  );

  const activeAnchoredSection = $derived.by((): PlanDiffSection | null => {
    if (!activeQuestion || !isDocumentFirstPlan) return null;
    const secId = questionSectionMap[activeQuestion.id];
    if (!secId || secId === UNANCHORED_SECTION_ID) return null;
    return sectionById.get(secId) ?? null;
  });

  const activeSectionPreview = $derived(
    activeAnchoredSection ? extractSectionPreview(activeAnchoredSection.rawBody, 190) : ''
  );

  const filesByQuestionId = $derived(
    Object.fromEntries(
      planQuestions.map((q) => [
        q.id,
        readyAttachments(store.getPendingAttachments(planQuestionDraftKey(decision.id, q.id)))
      ])
    )
  );
  const activeQuestionFiles = $derived(
    activeQuestion ? (filesByQuestionId[activeQuestion.id] ?? []) : []
  );

  const queuedSectionNotesCount = $derived(
    unsentDecisionNotes(planQuestions, draft, filesByQuestionId).length
  );

  const openReplies = $derived(
    isPlan ? openPlanReplies(orchestratorStore.planReplies, decision.id) : []
  );
  const openReplyQuotes = $derived(openReplies.flatMap((r) => r.quotes));
  const planHighlightQuotes = $derived.by(() => {
    const scQuote = sideChatOpen ? sideChatHighlightQuote(activeSideChat) : null;
    return scQuote ? [...openReplyQuotes, scQuote] : openReplyQuotes;
  });
  const activeReply = $derived(
    openReplies.find((r) => r.id === orchestratorStore.planReplyView[decision.id]) ?? null
  );
  const activeReplyId = $derived(activeReply?.id ?? null);
  const changesWaiting = $derived(
    formatChangesWaiting(orchestratorStore.planReplies, decision.id)
  );
  const previousReplies = $derived(
    isPlan
      ? findPreviousPlanReplies(
          orchestratorStore.decisions,
          orchestratorStore.planReplies,
          decision
        )
      : []
  );

  function patchDraft(patch: Partial<PlanDraft>) {
    orchestratorStore.updatePlanDraft(decision, patch);
  }

  const unreadPlanKey = $derived.by(() => {
    const art = primaryPlanArtifact;
    if (!art?.path || art.content?.trim()) return null;
    return [art.id, art.path, art.version ?? 1, art.updated_at ?? ''].join('|');
  });

  // why: live events replace the artifact object, so depending on it would repeat a failed read.
  $effect(() => {
    if (!unreadPlanKey) return;
    untrack(() => {
      if (primaryPlanArtifact) void orchestratorStore.loadPlanText(primaryPlanArtifact.id);
    });
  });

  let lastDecisionId: string | null = null;
  $effect(() => {
    const id = decision.id;
    if (id === lastDecisionId) return;
    lastDecisionId = id;
    untrack(() => {
      hold.reset();
      submitting = false;
      busyAction = null;
      excerptExpandedByQuestionId = {};
      pendingScrollSectionId = null;
      returnToDecisionStep = null;
      comparingPlan = false;
      decisionChatOpen = false;
      decisionChatByScope = {};
      decisionChatLoading = true;
      appliedFeedbackByScope = {};
      flashOptionId = null;
      if (flashTimer) {
        clearTimeout(flashTimer);
        flashTimer = null;
      }
      editingPlan = false;
      planDraft = '';
      planEditSplit = false;
      viewingBasePlan = false;
      confirmUnmergedApprove = false;
    });
    if (isPlan) {
      void orchestratorStore.loadPlanSideChats(id).catch(() => {});
    }
    void api
      .listOrchestratorDecisionChat(id)
      .then((res) => {
        if (lastDecisionId !== id) return;
        decisionChatByScope = groupDecisionChatMessagesByScope(res.messages ?? []);
      })
      .catch(() => {
        // Non-fatal; user can still open chat and start a fresh turn.
      })
      .finally(() => {
        if (lastDecisionId === id) {
          decisionChatLoading = false;
        }
      });
  });

  onDestroy(() => {
    if (flashTimer) clearTimeout(flashTimer);
  });

  // "View in plan" from a reply. Must stay after the reset above, which clears the scroll target.
  $effect(() => {
    const jump = orchestratorStore.planSectionJump;
    if (!jump || jump.decisionId !== decision.id) return;
    if (primaryPlanArtifact && !currentPlanMarkdown.trim()) return;
    untrack(() => {
      orchestratorStore.planSectionJump = null;
      decisionChatOpen = false;
      if (!isDocumentFirstPlan) return;
      patchDraft({ stepIndex: 0 });
      returnToDecisionStep = null;
      pendingScrollSectionId = findPlanSectionId(liveSections, jump.heading);
    });
  });

  $effect(() => {
    if (!activeReplyId) return;
    repliesScrollerEl
      ?.querySelector('[aria-current="true"]')
      ?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  });

  // Keep a calm consistent reading width for document-first Plan sheets across all steps.
  $effect(() => {
    onWideChange?.(isDocumentFirstPlan);
  });

  // Gracefully widen the card while side-by-side Plan comparison is open, restoring width when closed.
  $effect(() => {
    if (unmergedSideChats.length === 0 && confirmUnmergedApprove) {
      confirmUnmergedApprove = false;
    }
  });

  let lastSideChatTabToken: string | null = null;
  let lastSideChatEditKey: string | null = null;
  $effect(() => {
    if (!sideChatOpen || !activeSideChat) {
      lastSideChatTabToken = null;
      lastSideChatEditKey = null;
      return;
    }
    const token = `${decision.id}:${activeSideChat.id}`;
    const editKey = `${token}:${activeSideChat.edits.length}`;
    if (token !== lastSideChatTabToken) {
      lastSideChatTabToken = token;
      lastSideChatEditKey = editKey;
      const targetHeading = activeSideChat.section_heading;
      const targetText = activeSideChat.highlight_text;
      untrack(() => {
        viewingBasePlan = false;
        void jumpToSideChatPassage(targetHeading, targetText);
      });
      return;
    }
    if (editKey !== lastSideChatEditKey) {
      const prevCount = Number(lastSideChatEditKey?.split(':').pop() ?? 0);
      lastSideChatEditKey = editKey;
      if (activeSideChat.edits.length > prevCount) {
        const latestEdit = activeSideChat.edits[activeSideChat.edits.length - 1];
        const targetHeading = firstEditSectionHeading(latestEdit, activeSideChat);
        untrack(() => {
          viewingBasePlan = false;
          void jumpToSideChatPassage(targetHeading, null);
        });
      }
    }
  });

  $effect(() => {
    onCompareWideChange?.(sideChatOpen || (isPlanReadStep && comparingPlan && !activeReply));
  });

  $effect(() => {
    return () => {
      onCompareWideChange?.(false);
    };
  });

  const titleId = $derived(`orch-dec-title-${decision.id}`);
  const inputId = $derived(`orch-dec-input-${decision.id}`);
  const buildModelLabelId = $derived(`orch-dec-build-model-label-${decision.id}`);
  const buildModelDescId = $derived(`orch-dec-build-model-desc-${decision.id}`);
  const followupDraftKey = $derived(planNoteDraftKey(decision.id));
  const project = $derived(
    task?.project_id ? (store.projects.find((p) => p.id === task.project_id) ?? null) : null
  );
  const issueKey = $derived(assignedIssueKey(task));
  const internalId = $derived(internalTicketId(task, store.projectPrefixById));
  const loopBadge = $derived(task ? describeTaskLoopBadge(task) : null);
  const projectName = $derived(project?.name ?? null);
  const antigravityAvailable = $derived(
    isAntigravityProviderDetected(store.providerModels, store.agents, store.integrations)
  );
  const claudeAvailable = $derived(
    isClaudeProviderDetected(store.providerModels, store.agents, store.integrations)
  );
  const fallbackBuild = $derived(
    store.providerLimits && store.providerLimits.active_profile !== 'all'
      ? store.providerLimits.effective.build
      : null
  );
  const buildAgent = $derived(
    fallbackBuild?.agent || store.settings.orchestration_build_agent || DEFAULT_STAGE2_BUILD_AGENT
  );
  const buildModel = $derived(
    fallbackBuild?.model || store.settings.orchestration_build_model || DEFAULT_STAGE2_BUILD_MODEL
  );
  const limitReason = $derived(
    store.providerLimits ? activeLimitReason(store.providerLimits) : null
  );
  const taskOnLimitedProvider = $derived(usesLimitedProvider(store.providerLimits, task));
  const build = $derived(describeBuild({ model: buildModel }, store.providerModels));
  const canOfferOrchestratorNeon = $derived(
    canOfferOrchestratorNeonToggle({
      isPlan,
      currentTaskModel: task?.model,
      currentTaskAgentId: task?.agent_id,
      antigravityAvailable,
      targetBuildModel: buildModel,
      targetBuildAgentId: buildAgent,
      claudeAvailable
    })
  );
  const taskModelLabel = $derived(
    task?.model ? formatTaskModelLabel(task.model, store.providerModels) : ''
  );
  const willPromoteWorktree = $derived(
    Boolean(isPlan && !task?.worktree_path && (project ? project.default_use_worktree : true))
  );
  const bodyHeading = $derived(
    activeReply?.title ?? (activeQuestion ? activeQuestion.prompt : decision.title)
  );
  const showHeaderTitle = $derived(shouldShowCardHeaderTitle(task?.title, bodyHeading));

  const selectedOption = $derived(
    selectedOptionId && selectedOptionId !== OTHER_OPTION_ID
      ? (decision.options.find((o) => o.id === selectedOptionId) ?? null)
      : null
  );

  const activeQuestionAnswer = $derived.by((): PlanQuestionAnswerState | null => {
    if (!activeQuestion) return null;
    return (
      planAnswers[activeQuestion.id] ?? {
        optionId:
          activeQuestion.options.find((o) => o.recommended)?.id ??
          activeQuestion.options[0]?.id ??
          OTHER_OPTION_ID,
        customText: '',
        note: ''
      }
    );
  });

  const canAdvanceSubStep = $derived(
    activeQuestion
      ? isQuestionStepValid(activeQuestion, activeQuestionAnswer ?? undefined, activeQuestionFiles)
      : true
  );

  const canDiscussCurrentView = $derived(Boolean(activeQuestion) || !isPlan);
  const activeChatScopeKey = $derived(
    activeQuestion ? activeQuestion.id : ROOT_DECISION_CHAT_SCOPE
  );
  const activeChatScopeLabel = $derived(
    activeQuestion ? `Decision ${activeQuestionIndex + 1}` : 'Decision'
  );
  const activeScopeMessages = $derived(decisionChatByScope[activeChatScopeKey] ?? []);
  const activeAppliedFeedback = $derived(appliedFeedbackByScope[activeChatScopeKey] ?? null);
  const activeChatQuestionPrompt = $derived(
    activeQuestion ? activeQuestion.prompt : decision.question
  );
  const activeChatOptions = $derived(activeQuestion ? activeQuestion.options : decision.options);
  const activeChatAllowCustom = $derived(
    activeQuestion ? activeQuestion.allow_custom !== false : true
  );
  const activeChatCurrentOptionId = $derived(
    activeQuestion ? (activeQuestionAnswer?.optionId ?? null) : selectedOptionId
  );
  const activeChatCurrentNote = $derived(
    activeQuestion
      ? activeQuestionAnswer?.optionId === OTHER_OPTION_ID
        ? (activeQuestionAnswer?.customText ?? '')
        : (activeQuestionAnswer?.note ?? '')
      : noteDraft
  );

  const stepNoteValue = $derived(
    activeQuestionAnswer
      ? activeQuestionAnswer.optionId === OTHER_OPTION_ID
        ? activeQuestionAnswer.customText
        : activeQuestionAnswer.note
      : ''
  );
  function setStepNote(value: string) {
    if (!activeQuestion || !activeQuestionAnswer) return;
    updatePlanQuestionAnswer(
      activeQuestion.id,
      activeQuestionAnswer.optionId === OTHER_OPTION_ID ? { customText: value } : { note: value }
    );
  }

  const pendingFollowupExtras = $derived(
    store.getPendingAttachments(followupDraftKey).length > 0
  );
  const anyFollowupUploading = $derived(
    [
      followupDraftKey,
      ...planQuestions.map((q) => planQuestionDraftKey(decision.id, q.id))
    ].some((key) => store.getPendingAttachments(key).some((item) => item.uploading))
  );
  const hasDiscourse = $derived(
    noteDraft.trim().length > 0 || pendingFollowupExtras
  );
  const reviseButtonLabel = $derived(formatRevisePlanLabel(queuedSectionNotesCount));
  const planComposerPlaceholder = $derived(
    isApproveStep
      ? 'Add build guidance, or send changes to revise the plan…'
      : 'Add a note or nuance for this plan… (optional)'
  );

  const canConfirm = $derived.by(() => {
    if (busy || anyFollowupUploading) return false;
    if (activeStep?.kind === 'plan') return true;
    if (activeStep?.kind === 'decision') return canAdvanceSubStep;
    if (isPlan) return true;
    if (selectedOption) return true;
    return hasDiscourse;
  });

  const returnToDecisionLabel = $derived.by(() => {
    if (returnToDecisionStep === null) return null;
    const step = walkthroughSteps[returnToDecisionStep];
    return step?.kind === 'decision' ? step.label : null;
  });

  function hasTextSelection(): boolean {
    if (typeof window === 'undefined') return false;
    const sel = window.getSelection();
    return Boolean(sel && !sel.isCollapsed && sel.toString().trim().length > 0);
  }

  function pickOption(optId: string) {
    if (hasTextSelection()) return;
    patchDraft({ selectedOptionId: optId });
    if (optId === OTHER_OPTION_ID) {
      requestAnimationFrame(() => followupInputRef?.focus());
    }
  }

  function updatePlanQuestionAnswer(questionId: string, patch: Partial<PlanQuestionAnswerState>) {
    const existing = planAnswers[questionId] ?? {
      optionId: OTHER_OPTION_ID,
      customText: '',
      note: ''
    };
    patchDraft({ answers: { ...planAnswers, [questionId]: { ...existing, ...patch } } });
  }

  function pickQuestionOption(questionId: string, optId: string) {
    if (hasTextSelection()) return;
    updatePlanQuestionAnswer(questionId, { optionId: optId });
    if (optId === OTHER_OPTION_ID) {
      requestAnimationFrame(() => stepNoteRef?.focus());
    }
  }

  function jumpToStep(target: number, options?: { keepReturnLink?: boolean; preserveScroll?: boolean }) {
    if (!hasStepper) return;
    decisionChatOpen = false;
    const clamped = Math.max(0, Math.min(walkthroughSteps.length - 1, target));
    patchDraft({ stepIndex: clamped, visitedMaxStep: Math.max(visitedMaxStep, clamped) });
    orchestratorStore.closePlanReply(decision.id);
    if (!options?.keepReturnLink) {
      returnToDecisionStep = null;
    }
    if (!options?.preserveScroll && cardBodyEl) {
      cardBodyEl.scrollTop = 0;
    }
  }

  function jumpToQuestionIndex(qIdx: number) {
    const offset = isDocumentFirstPlan ? 1 : 0;
    jumpToStep(offset + qIdx);
  }

  function viewSectionInPlan(sectionId: string) {
    if (!isDocumentFirstPlan || !hasStepper) return;
    returnToDecisionStep = safeStepIndex;
    pendingScrollSectionId = sectionId;
    jumpToStep(0, { keepReturnLink: true, preserveScroll: true });
  }

  function nextStep() {
    if (!hasStepper) return;
    if (activeStep?.kind === 'decision' && !canAdvanceSubStep) {
      stepNoteRef?.focus();
      return;
    }
    jumpToStep(safeStepIndex + 1);
  }

  function prevStep() {
    if (!hasStepper || safeStepIndex <= 0) return;
    jumpToStep(safeStepIndex - 1);
  }

  function toggleExcerpt(questionId: string) {
    excerptExpandedByQuestionId = {
      ...excerptExpandedByQuestionId,
      [questionId]: !(excerptExpandedByQuestionId[questionId] ?? true)
    };
  }

  function triggerOptionFlash(optId: string) {
    flashOptionId = optId;
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => {
      flashOptionId = null;
      flashTimer = null;
    }, 900);
  }

  function handleScopeMessagesChange(next: OrchDecisionChatMessage[]) {
    decisionChatByScope = {
      ...decisionChatByScope,
      [activeChatScopeKey]: next
    };
  }

  function handleApplyChatOutcome(
    kind: 'smart' | 'custom' | 'note',
    parsed: ParsedDecisionChatReply,
    editedText?: string | null
  ) {
    const scopeKey = activeChatScopeKey;
    const applied = resolveSmartApplyAction({
      kind,
      parsed,
      editedText,
      options: activeChatOptions,
      currentOptionId: activeChatCurrentOptionId,
      existingNote: activeChatCurrentNote,
      allowCustom: activeChatAllowCustom
    });

    if (activeQuestion && activeQuestionAnswer) {
      const patch: Partial<PlanQuestionAnswerState> = {
        optionId: applied.optionId
      };
      if (applied.customText !== undefined) {
        patch.customText = applied.customText;
      }
      if (applied.note !== undefined) {
        patch.note = applied.note;
      }
      updatePlanQuestionAnswer(activeQuestion.id, patch);
    } else {
      patchDraft({ selectedOptionId: applied.optionId });
      const chatNote = applied.customText ?? applied.note;
      if (chatNote !== undefined) patchDraft({ note: chatNote });
    }

    appliedFeedbackByScope = {
      ...appliedFeedbackByScope,
      [scopeKey]: applied.feedbackLabel
    };
    decisionChatOpen = false;
    triggerOptionFlash(applied.optionId);
    store.showToast(stripStatusRefs(applied.feedbackLabel), { variant: 'success' });
  }

  function openReply(replyId: string) {
    decisionChatOpen = false;
    orchestratorStore.closePlanSideChat(decision.id);
    orchestratorStore.openPlanReply(decision.id, replyId);
  }

  async function jumpToSideChatPassage(
    heading: string | null | undefined,
    highlightText?: string | null
  ) {
    if (!isDocumentFirstPlan) return;
    if (hasStepper && safeStepIndex !== 0) {
      patchDraft({ stepIndex: 0 });
      await tick();
    }
    requestAnimationFrame(() => {
      void planDocRef?.scrollToHeading(heading, highlightText, true);
    });
  }

  function toggleSideChats() {
    if (sideChatOpen) {
      orchestratorStore.closePlanSideChat(decision.id);
      return;
    }
    const targetId = activeSideChatId ?? sideChats[sideChats.length - 1]?.id ?? null;
    if (!targetId) return;
    editingPlan = false;
    decisionChatOpen = false;
    orchestratorStore.closePlanReply(decision.id);
    viewingBasePlan = false;
    orchestratorStore.selectPlanSideChat(decision.id, targetId);
  }

  export function openSideChat(highlightText: string, sectionHeading?: string | null) {
    const cleaned = highlightText.trim();
    if (!isPlan || !cleaned) return;
    editingPlan = false;
    decisionChatOpen = false;
    orchestratorStore.closePlanReply(decision.id);
    viewingBasePlan = false;
    if (hasStepper && safeStepIndex !== 0) {
      patchDraft({ stepIndex: 0 });
    }
    void orchestratorStore
      .createPlanSideChat(decision.id, {
        highlight_text: cleaned,
        section_heading: sectionHeading ?? null,
        title: deriveSideChatTabTitle(cleaned)
      })
      .catch((err: unknown) => {
        store.showErrorToast(err instanceof Error ? err.message : 'Failed to open side chat', {
          autoFix: false
        });
      });
  }

  function handleSideChatLiveEdit(edit: OrchPlanSideChatEdit, updatedSideChat: OrchPlanSideChat) {
    viewingBasePlan = false;
    void jumpToSideChatPassage(firstEditSectionHeading(edit, updatedSideChat), null);
  }

  async function mergeAllAndApprove() {
    if (mergingAllSideChats || busy) return;
    mergingAllSideChats = true;
    try {
      const pending = unmergedSideChats.slice();
      for (const tab of pending) {
        await orchestratorStore.mergePlanSideChat(decision.id, tab.id);
      }
      confirmUnmergedApprove = false;
      await submitPlan('approve', undefined, true);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to merge side chats', {
        autoFix: false
      });
    } finally {
      mergingAllSideChats = false;
    }
  }

  export function insertQuote(
    quotedText: string,
    sourceLabel?: string | null,
    sectionHeading?: string | null
  ) {
    if (activeReply) {
      planReplyPaneRef?.insertQuote(quotedText, sourceLabel ?? activeReply.title);
      return;
    }
    if (decisionChatOpen && decisionChatRef) {
      decisionChatRef.insertQuote(quotedText, sourceLabel ?? activeChatScopeLabel);
      return;
    }
    if (activeQuestion && activeQuestionAnswer) {
      stepNoteRef?.insertQuote(quotedText, sourceLabel ?? activeChatScopeLabel);
      return;
    }
    if (isPlan) {
      patchDraft({ quotes: trackPlanQuote(draft.quotes, quotedText, sectionHeading ?? null) });
    }
    followupInputRef?.insertQuote(quotedText, sourceLabel ?? decision.title);
  }

  export function focusInput() {
    if (activeReply) {
      planReplyPaneRef?.focusInput();
    } else if (decisionChatOpen && decisionChatRef) {
      decisionChatRef.focus();
    } else if (activeQuestion) {
      stepNoteRef?.focus();
    } else {
      followupInputRef?.focus();
    }
  }

  async function holdCard() {
    const target = decision;
    if (await hold.hold()) orchestratorStore.updatePlanDraft(target, { note: '' });
  }

  function submitFromPlanComposer() {
    if (holding) {
      void holdCard();
      return;
    }
    const hasFeedback = hasDiscourse || queuedSectionNotesCount > 0;
    if (hasFeedback) {
      void submitPlan('revise');
    } else if ((isApproveStep || !hasStepper) && openReplies.length === 0) {
      // With replies open, an empty Enter would close them and start the build.
      void submitPlan('approve');
    }
  }

  function captureQuestionFiles() {
    return planQuestions.map((q) => {
      const draftKey = planQuestionDraftKey(decision.id, q.id);
      const items = store.getPendingAttachments(draftKey);
      const custom = planAnswers[q.id]?.optionId === OTHER_OPTION_ID;
      return {
        draftKey,
        keys: new Set(items.map((item) => item.key)),
        spentKeys: new Set(
          custom ? [] : items.filter((item) => item.attachment).map((item) => item.key)
        )
      };
    });
  }

  function withQuestionFiles(
    noteFiles: Attachment[],
    questions: readonly OrchDecisionQuestion[] = planQuestions
  ): Attachment[] {
    const all = [...questions.flatMap((q) => filesByQuestionId[q.id] ?? []), ...noteFiles];
    return [...new Map(all.map((a) => [a.id, a])).values()];
  }

  /** `updateRequest` asks for a new plan version even without a note, or while replies are open. */
  async function submitPlan(
    action: 'approve' | 'revise',
    updateRequest?: string,
    skipUnmergedGuard = false
  ) {
    if (busy || anyFollowupUploading) return;
    if (action === 'approve' && !skipUnmergedGuard && unmergedSideChats.length > 0) {
      confirmUnmergedApprove = true;
      return;
    }
    confirmUnmergedApprove = false;
    const payload = followupInputRef?.getPayload();
    const pendingAttachments = store.getPendingAttachments(followupDraftKey);
    const attachments = payload
      ? payload.attachments
      : pendingAttachments
          .map((item) => item.attachment)
          .filter((a): a is Attachment => a !== null);
    const discourse = [payload ? payload.text : noteDraft.trim(), updateRequest]
      .filter(Boolean)
      .join('\n\n');
    const target = decision;
    const attachmentDraftKey = followupDraftKey;
    const attachmentKeys = new Set(pendingAttachments.map((item) => item.key));

    if (action === 'revise' && !updateRequest) {
      const quotes = activePlanQuotes(discourse, draft.quotes);
      const route = routePlanSend({
        note: discourse,
        activeQuoteCount: quotes.length,
        openReplyCount: openReplies.length,
        attachmentCount: attachments.length,
        unsentDecisionNoteCount: queuedSectionNotesCount
      });
      if (route === 'needs-note') {
        followupInputRef?.focus();
        store.showToast('Add a note saying what to change, then send');
        return;
      }
      if (route === 'replies') {
        try {
          await orchestratorStore.sendPlanReplies(target, {
            content: discourse,
            quotes,
            attachments
          });
          store.clearPendingAttachments(attachmentDraftKey, attachmentKeys);
        } catch (e: unknown) {
          store.showErrorToast(e instanceof Error ? e.message : 'Failed to send your note', {
            autoFix: false
          });
        }
        return;
      }
      if (route === 'held-note') {
        await sendHeldNote(discourse, attachments, attachmentKeys);
        return;
      }
      if (route === 'nothing') return;
    }

    if (
      action === 'revise' &&
      !updateRequest &&
      needsRevisionComment({
        hasStepper,
        isApproveStep,
        noteDraft,
        readyAttachmentsCount: attachments.length,
        queuedSectionNotesCount
      })
    ) {
      followupInputRef?.focus();
      store.showToast('Add a note saying what to change, then send');
      return;
    }

    if (
      action === 'revise' &&
      !discourse &&
      attachments.length === 0 &&
      queuedSectionNotesCount === 0
    ) {
      followupInputRef?.focus();
      store.showToast('Add a decision note or overall note so the thread knows what to revise');
      return;
    }

    submitting = true;
    busyAction = updateRequest ? 'update' : action;
    try {
      const answer = formatPlanSubmission({
        action,
        questions: planQuestions,
        answers: planAnswers,
        discourse,
        selectedOptionLabel: !hasSubDecisions && selectedOption ? selectedOption.label : null,
        sectionHeadingsByQuestionId,
        filesByQuestionId
      });
      const stage2Model = resolvePlanApprovalBuildModel({
        isPlan,
        action,
        useOrchestratorNeon: canOfferOrchestratorNeon && useOrchestratorNeon,
        currentTaskModel: task?.model,
        targetBuildModel: buildModel
      });
      const sentNotes = markDecisionNotesSent(planQuestions, draft);
      const sentFiles = markDecisionFilesSent(planQuestions, draft, filesByQuestionId);
      const questionFiles = captureQuestionFiles();
      const promotesWorktree = willPromoteWorktree;
      const stage2ModelLabel = build.name;
      await orchestratorStore.resolveDecision(
        target.id,
        answer,
        !hasSubDecisions && selectedOption ? selectedOption.id : undefined,
        true,
        withQuestionFiles(attachments),
        action,
        stage2Model,
        stage2Model ? buildAgent : undefined
      );
      const switchedBuildModel = Boolean(stage2Model);
      store.showToast(
        action === 'approve'
          ? switchedBuildModel
            ? promotesWorktree
              ? `Plan approved — promoting worktree & building with ${stage2ModelLabel}`
              : `Plan approved — building with ${stage2ModelLabel}`
            : promotesWorktree
              ? 'Plan approved — promoting worktree & starting build'
              : 'Plan approved — starting build'
          : 'Revision requested — updating plan read-only',
        { variant: 'success' }
      );
      if (action === 'approve') {
        orchestratorStore.clearPlanDraft(target.id);
      } else {
        orchestratorStore.updatePlanDraft(target, {
          note: '',
          quotes: [],
          sentNotes,
          sentFiles
        });
      }
      store.clearPendingAttachments(attachmentDraftKey, attachmentKeys);
      for (const file of questionFiles) {
        store.clearPendingAttachments(
          file.draftKey,
          action === 'approve' ? file.keys : file.spentKeys
        );
      }
    } catch (e: unknown) {
      store.showErrorToast(
        e instanceof Error
          ? e.message
          : action === 'approve'
            ? 'Failed to approve plan'
            : 'Failed to request revisions'
      );
    } finally {
      submitting = false;
      busyAction = null;
    }
  }

  async function sendHeldNote(
    discourse: string,
    attachments: Attachment[],
    attachmentKeys: Set<string>
  ) {
    const target = decision;
    const attachmentDraftKey = followupDraftKey;
    const sentNotes = markDecisionNotesSent(planQuestions, draft);
    const sentFiles = markDecisionFilesSent(planQuestions, draft, filesByQuestionId);
    const questionFiles = captureQuestionFiles();
    const content =
      formatHeldPlanNote({
        questions: planQuestions,
        draft,
        discourse,
        sectionHeadingsByQuestionId,
        filesByQuestionId
      }) || 'See the attached files.';
    submitting = true;
    busyAction = 'revise';
    try {
      await orchestratorStore.addPlanNote(target, {
        content,
        attachments: withQuestionFiles(
          attachments,
          unsentDecisionNotes(planQuestions, draft, filesByQuestionId)
        )
      });
      orchestratorStore.updatePlanDraft(target, { note: '', quotes: [], sentNotes, sentFiles });
      store.clearPendingAttachments(attachmentDraftKey, attachmentKeys);
      for (const file of questionFiles) {
        store.clearPendingAttachments(file.draftKey, file.spentKeys);
      }
      store.showToast('Added to the next plan update', { variant: 'success' });
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to add your note');
    } finally {
      submitting = false;
      busyAction = null;
    }
  }

  export async function confirmPrimary() {
    // After finishing a reply the view moves on, so a repeated key press could approve a build or
    // cancel a thread.
    if (activeReply || decisionChatOpen) return;
    if (holding) {
      await holdCard();
      return;
    }
    if (activeStep?.kind === 'plan' || activeStep?.kind === 'decision') {
      nextStep();
      return;
    }
    if (isPlan) {
      await submitPlan('approve');
      return;
    }
    await sendAnswer();
  }

  async function sendAnswer() {
    if (!canConfirm) {
      if (selectedOptionId === OTHER_OPTION_ID) followupInputRef?.focus();
      return;
    }
    submitting = true;
    busyAction = 'approve';
    // Once the answer lands the deck reuses this card for the next one, so read this card first.
    const target = decision;
    const option = selectedOption;
    const attachmentDraftKey = followupDraftKey;
    const attachmentKeys = new Set(
      store.getPendingAttachments(attachmentDraftKey).map((item) => item.key)
    );
    try {
      const payload = followupInputRef?.getPayload();
      const note = payload ? payload.text : noteDraft.trim();
      const attachments = payload?.attachments ?? [];
      if (option) {
        const answer = note ? `${option.label}\n\nAdditional guidance:\n${note}` : option.label;
        await orchestratorStore.resolveDecision(target.id, answer, option.id, true, attachments);
        store.showToast(`Decision sent: ${stripStatusRefs(option.label)}`, { variant: 'success' });
      } else {
        await orchestratorStore.resolveDecision(target.id, note, undefined, true, attachments);
        store.showToast('Decision sent', { variant: 'success' });
      }
      orchestratorStore.clearPlanDraft(target.id);
      store.clearPendingAttachments(attachmentDraftKey, attachmentKeys);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to send decision');
    } finally {
      submitting = false;
      busyAction = null;
    }
  }

  export async function dismissSecondary() {
    if (activeReply || decisionChatOpen || busy) return;
    submitting = true;
    busyAction = 'dismiss';
    const target = decision;
    const dismissingPlan = isPlan;
    const noteDraftKey = followupDraftKey;
    const noteKeys = new Set(store.getPendingAttachments(noteDraftKey).map((item) => item.key));
    const questionFiles = captureQuestionFiles();
    try {
      await orchestratorStore.dismissDecision(target.id);
      orchestratorStore.clearPlanDraft(target.id);
      if (dismissingPlan) {
        store.clearPendingAttachments(noteDraftKey, noteKeys);
        for (const file of questionFiles) {
          store.clearPendingAttachments(file.draftKey, file.keys);
        }
      }
      store.showToast(
        dismissingPlan ? 'Plan dismissed — thread closed' : 'Decision dismissed — thread cancelled'
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to dismiss decision');
    } finally {
      submitting = false;
      busyAction = null;
    }
  }
  async function handleToggleAutonomy(next: boolean) {
    if (!task) return;
    try {
      const res = await orchestratorStore.setTaskAutonomy(task.id, next ? 'full' : 'off');
      if (res && res.auto_resolved_decision_ids.length > 0) {
        store.showToast('Autonomous mode enabled — auto-resolved pending card', {
          variant: 'success'
        });
      }
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : 'Failed to update autonomous mode',
        { autoFix: false }
      );
    }
  }
</script>

{#snippet summaryBody()}
  <MessageMarkdown
    content={decision.summary}
    messageId={`decision-summary-${decision.id}`}
    suppressArtifactIds={planSuppressedArtifactIds}
  />
{/snippet}

<article
  id={`orch-decision-${decision.id}`}
  class="deck-card"
  data-autofix-task={task?.id}
  data-autofix-artifact={primaryPlanArtifact?.id}
  data-autofix-artifact-kind={primaryPlanArtifact?.kind}
  data-autofix-artifact-path={primaryPlanArtifact?.path}
  data-pending-card={decision.id}
  data-card-kind={isPlan ? 'plan' : 'decision'}
  aria-labelledby={titleId}
>
  <header class="card-head">
    <div class="card-head-left">
      <span class="kind-label" class:plan={isPlan} class:decision={!isPlan}>
        <span class="kind-dot" class:plan={isPlan} class:warn={!isPlan} aria-hidden="true"></span>
        {isPlan ? 'Plan' : 'Decision'}
      </span>
      {#if isAutoFixTask(task)}
        <Badge size="xs" tone="accent">Auto-fix</Badge>
      {/if}
      {#if loopBadge}
        <Badge size="xs" tone={loopBadge.tone} title={loopBadge.detail}>{loopBadge.label}</Badge>
      {/if}
      {#if issueKey}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item issue-key" title={`This thread is assigned ${issueKey}`}><IssueLinkedText text={issueKey} /></span>
      {:else if internalId}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item internal-ticket-key" title="Internal ticket">{internalId}</span>
      {/if}
      {#if showHeaderTitle && task}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="card-thread-name" title={stripStatusRefs(task.title)}><IssueLinkedText text={task.title} /></span>
      {/if}
      {#if projectName}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item">{projectName}</span>
      {/if}
      {#if task?.branch}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item mono">
          <GitBranch size={11} aria-hidden="true" />
          {task.branch}
        </span>
      {/if}
      {#if task?.node_name}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item" title={`Runs on ${task.node_name}`}>
          <Server size={11} aria-hidden="true" />
          {task.node_name}
        </span>
      {/if}
      {#if task?.model}
        <span class="meta-sep" aria-hidden="true">·</span>
        {#if onFlagWrongModel}
          {@const flagged = orchestratorStore.flaggedTaskIds.has(task.id)}
          <button
            type="button"
            class="meta-model-flag"
            class:flagged
            title={withStandingInNote(
              flagged
                ? `${taskModelLabel || task.model} — Model flagged (click to submit another note)`
                : `${taskModelLabel || task.model} — Click to flag wrong model`,
              task,
              store.providerModels
            )}
            aria-label={`Flag wrong model (${taskModelLabel || task.model})`}
            onclick={() => onFlagWrongModel(task)}
          >
            <span>{taskModelLabel || task.model}</span>
            <Flag size={10} class="meta-flag-icon" aria-hidden="true" />
          </button>
        {:else}
          <span
            class="meta-item"
            title={withStandingInNote(formatCompactTaskModelLabel(task.model, store.providerModels)?.fullLabel ?? task.model, task, store.providerModels)}
          >
            {taskModelLabel || task.model}
          </span>
        {/if}
      {/if}
      {#if isDocumentFirstPlan && displayPlanVersion >= 2}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item accent mono">
          v{displayPlanVersion}{primaryPlanArtifact?.edited_by_user ? ' · You' : ''}
        </span>
      {/if}
    </div>

    <div class="card-head-right">
      {#if task && decision.kind !== 'results' && task.status !== 'cancelled'}
        <AutonomyToggle
          enabled={task.autonomy_mode === 'full'}
          busy={orchestratorStore.isTaskAutonomyBusy(task.id)}
          taskTitle={task.title}
          onToggle={handleToggleAutonomy}
        />
      {/if}
      {#if activeReply}
        {@const position = planReplyPosition(orchestratorStore.planReplies, activeReply)}
        <span class="deck-pos">Reply {position.index} / {position.total}</span>
      {:else if hasStepper}
        <span class="deck-pos" class:confirm={isApproveStep}>
          Step {safeStepIndex + 1} / {walkthroughSteps.length}
        </span>
      {:else}
        <span class="deck-pos">{deckIndex + 1} / {deckTotal}</span>
      {/if}
    </div>
  </header>

  <LinearRelationsStrip issueKey={issueKey} />

  {#if hasStepper}
    <nav class="plan-stepper" aria-label="Plan review steps">
      <div class="stepper-crumbs">
        {#each walkthroughSteps as step, idx (`${step.kind}-${idx}`)}
          {@const current = idx === safeStepIndex}
          {@const active = current && !activeReply}
          {@const done =
            !current &&
            (idx < safeStepIndex || (visitedMaxStep > idx && idx < walkthroughSteps.length - 1))}
          {#if idx > 0}
            <span class="step-sep" aria-hidden="true">›</span>
          {/if}
          <button
            type="button"
            class="step-crumb"
            class:active
            class:done
            aria-current={active ? 'step' : undefined}
            title={step.kind === 'decision' ? stripStatusRefs(step.question.prompt) : step.label}
            onclick={() => jumpToStep(idx)}
          >
            {#if done}
              <Check size={11} class="step-check" aria-hidden="true" />
            {/if}
            <span>{step.label}</span>
          </button>
        {/each}
      </div>

      {#if canDiscussCurrentView && !activeReply}
        <button
          type="button"
          class="discuss-toggle"
          class:open={decisionChatOpen}
          aria-pressed={decisionChatOpen}
          title={decisionChatOpen
            ? 'Return to decision options'
            : `Open full-card chat for ${activeChatScopeLabel}`}
          onclick={() => {
            orchestratorStore.closePlanSideChat(decision.id);
            decisionChatOpen = !decisionChatOpen;
          }}
        >
          <MessageSquare size={12} aria-hidden="true" />
          <span>Discuss</span>
          {#if activeScopeMessages.length > 0}
            <span class="discuss-count">{activeScopeMessages.length}</span>
          {/if}
        </button>
      {:else if sideChatOpen && activeSideChat && activeSideChatEditCount > 0}
        <div class="branch-pill" role="status">
          <span class="branch-dot" aria-hidden="true"></span>
          <span>
            Branch · {activeSideChatEditCount} live {activeSideChatEditCount === 1 ? 'edit' : 'edits'}
          </span>
          <button
            type="button"
            class="branch-toggle-btn"
            onclick={() => (viewingBasePlan = !viewingBasePlan)}
          >
            {viewingBasePlan ? 'Back to branch' : 'View base'}
          </button>
        </div>
      {/if}
    </nav>
  {/if}

  {#if openReplies.length > 0}
    <nav class="plan-stepper" aria-label="Plan replies">
      {#if !hasStepper}
        <div class="stepper-crumbs plan-replies-home">
          <button
            type="button"
            class="step-crumb"
            class:active={!activeReply}
            aria-current={activeReply ? undefined : 'true'}
            onclick={() => orchestratorStore.closePlanReply(decision.id)}
          >
            Plan
          </button>
        </div>
      {/if}
      <span class="plan-replies-label">Replies</span>
      <div bind:this={repliesScrollerEl} class="stepper-crumbs plan-replies-list">
        {#each openReplies as reply (reply.id)}
          {@const active = reply.id === activeReplyId}
          {@const replyState = planReplyState(reply)}
          <button
            type="button"
            class="step-crumb"
            class:active
            aria-current={active ? 'true' : undefined}
            title={stripStatusRefs(reply.title)}
            onclick={() => openReply(reply.id)}
          >
            {#if replyState === 'working'}
              <Spinner size={9} />
            {:else}
              <span
                class="reply-crumb-dot"
                class:failed={replyState === 'failed'}
                class:ready={replyState === 'ready'}
                aria-hidden="true"
              ></span>
            {/if}
            <span class="reply-crumb-title">{stripStatusRefs(reply.title)}</span>
            <span class="sr-only">{REPLY_STATE_LABELS[replyState]}</span>
          </button>
        {/each}
      </div>
      {#if changesWaiting}
        <span class="plan-replies-waiting">{changesWaiting}</span>
      {/if}
    </nav>
  {/if}

  {#if activeReply}
    {#key activeReply.id}
      <PlanReplyPane
        bind:this={planReplyPaneRef}
        reply={activeReply}
        {titleId}
        planMarkdown={currentPlanMarkdown}
      />
    {/key}
  {:else if decisionChatOpen && canDiscussCurrentView}
    <DecisionChatPane
      bind:this={decisionChatRef}
      decisionId={decision.id}
      questionId={activeChatScopeKey}
      scopeLabel={activeChatScopeLabel}
      questionPrompt={activeChatQuestionPrompt}
      options={activeChatOptions}
      allowCustom={activeChatAllowCustom}
      currentOptionId={activeChatCurrentOptionId}
      currentNote={activeChatCurrentNote}
      anchoredSectionHeading={activeAnchoredSection?.heading ?? null}
      anchoredSectionBody={activeAnchoredSection?.rawBody ?? null}
      messages={activeScopeMessages}
      loading={decisionChatLoading}
      onMessagesChange={handleScopeMessagesChange}
      onApplyOutcome={handleApplyChatOutcome}
      onBack={() => (decisionChatOpen = false)}
    />
  {:else}
  <div class="plan-split-layout" class:split-open={sideChatOpen && Boolean(activeSideChat)}>
  <div class="plan-split-main">
  {#if task && isThreadUnblocked(task)}
    <UnblockedStrip
      {task}
      onUpdatePlan={isPlan ? () => void submitPlan('revise', UPDATE_PLAN_REQUEST) : undefined}
      updating={busyAction === 'update'}
      disabled={busy || anyFollowupUploading}
    />
  {/if}
  <div class="card-body" bind:this={cardBodyEl}>
    {#snippet stage2BuildModelToggle()}
      {#if canOfferOrchestratorNeon}
        <div
          class="build-model-row"
          class:active={useOrchestratorNeon}
          data-stage2-model-toggle={decision.id}
        >
          <div class="build-model-copy">
            <div class="build-model-top">
              <span id={buildModelLabelId} class="build-model-title">{build.cardTitle}</span>
            </div>
            <span id={buildModelDescId} class="build-model-desc">
              {#if useOrchestratorNeon}
                {#if limitReason}{limitReason}, so this uses your fallback models. {/if}{build.cardDescription}
              {:else if limitReason && taskOnLimitedProvider}
                {limitReason}, so Roger still moves this build to a fallback model.
              {:else}
                Keeps {taskModelLabel || 'current model'} for this build instead of switching to {build.name}.
              {/if}
            </span>
          </div>
          <Switch
            size="sm"
            bind:checked={
              () => useOrchestratorNeon,
              (checked) => patchDraft({ useOrchestratorNeon: checked })
            }
            labelledBy={buildModelLabelId}
            describedBy={buildModelDescId}
            disabled={busy}
          />
        </div>
      {/if}
    {/snippet}

    {#snippet fromReplies()}
      {#if previousReplies.length > 0}
        <section class="from-replies" aria-labelledby={`${titleId}-replies`}>
          <h3 id={`${titleId}-replies`} class="from-replies-title">From your replies</h3>
          <ul class="from-replies-list">
            {#each previousReplies as reply (reply.id)}
              <li class="from-replies-row" class:dismissed={reply.status === 'dismissed'}>
                <span class="from-replies-name selectable"><IssueLinkedText text={reply.title} /></span>
                <span class="from-replies-status" class:applied={reply.status === 'applied'}>
                  {reply.status === 'applied' ? 'Applied' : 'Dismissed'}
                </span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    {/snippet}

    {#if isPlanReadStep && primaryPlanArtifact}
      <!-- Step 0: Read Plan (clean, flat Linear-style Plan document with zero inline decision clutter) -->
      <div class="plan-doc-top">
        <div class="plan-doc-title-row">
          <h2 id={titleId} class="card-title selectable"><IssueLinkedText text={decision.title} /></h2>
          <div class="plan-doc-actions">
            {#if sideChats.length > 0}
              <button
                type="button"
                class="ghost-link-btn"
                class:active-pill={sideChatOpen}
                aria-pressed={sideChatOpen}
                title={sideChatOpen ? 'Hide side chat panel' : 'Open side chat panel'}
                onclick={toggleSideChats}
              >
                {#if orchestratorStore.hasStreamingPlanSideChat(decision.id)}
                  <Spinner size={10} />
                {:else}
                  <MessageSquare size={11} aria-hidden="true" />
                {/if}
                <span>
                  {sideChats.length === 1 ? 'Side chat' : `Side chats (${sideChats.length})`}
                </span>
              </button>
            {/if}
            {#if !editingPlan}
              <button
                type="button"
                class="ghost-link-btn"
                title="Edit plan directly before approving"
                onclick={startPlanEdit}
              >
                <Pencil size={11} aria-hidden="true" />
                <span>Edit Plan</span>
              </button>
            {/if}
            {#if onExpandArtifact}
              <button
                type="button"
                class="ghost-link-btn"
                title="Open Plan full-screen"
                onclick={() => onExpandArtifact?.({ kind: 'artifact', artifactId: primaryPlanArtifact.id })}
              >
                <span>Full screen</span>
                <ArrowUpRight size={12} aria-hidden="true" />
              </button>
            {/if}
          </div>
        </div>
        {#if issueKey}
          <PlanTicketContext
            {issueKey}
            collapsedByDefault={displayPlanVersion >= 2}
            resetKey={`${decision.id}:${displayPlanVersion}`}
          />
        {/if}
        {#if !hasStepper && sideChatOpen && activeSideChat && activeSideChatEditCount > 0}
          <div class="branch-pill inline" role="status">
            <span class="branch-dot" aria-hidden="true"></span>
            <span>
              Branch · {activeSideChatEditCount} live {activeSideChatEditCount === 1 ? 'edit' : 'edits'}
            </span>
            <button
              type="button"
              class="branch-toggle-btn"
              onclick={() => (viewingBasePlan = !viewingBasePlan)}
            >
              {viewingBasePlan ? 'Back to branch' : 'View base'}
            </button>
          </div>
        {/if}
        {#if decision.summary && decision.summary.trim()}
          {@render summaryBody()}
        {/if}

        {#if showPlanInlineStage}
          <InlineArtifactStage
            {task}
            resetKey={decision.id}
            artifacts={companionArtifacts}
            hiddenArtifactCount={curated.hiddenCount}
            {explainerStatus}
            onRetryExplainer={() => void orchestratorStore.retryPlanExplainer(decision.id)}
            onExpand={onExpandArtifact}
            onOpenAllArtifacts={task && onOpenAllArtifacts
              ? () => onOpenAllArtifacts?.(task.id)
              : undefined}
          />
        {/if}
      </div>

      {#if editingPlan}
        <div class="inline-plan-editor">
          <div class="inline-plan-bar">
            <span class="inline-plan-label">Editing Plan Spec (v{displayPlanVersion} → v{displayPlanVersion + 1})</span>
            <div class="inline-plan-acts">
              <button
                type="button"
                class="ghost-link-btn"
                class:active-pill={planEditSplit}
                onclick={() => (planEditSplit = !planEditSplit)}
              >
                <Columns2 size={11} aria-hidden="true" />
                <span>{planEditSplit ? 'Hide Preview' : 'Live Preview'}</span>
              </button>
              <button
                type="button"
                class="ghost-link-btn"
                onclick={cancelPlanEdit}
              >
                <X size={11} aria-hidden="true" />
                <span>Cancel</span>
              </button>
              <button
                type="button"
                class="inline-plan-save"
                disabled={!planDraftDirty || savingPlan}
                onclick={() => void savePlanEdit()}
              >
                <Save size={11} aria-hidden="true" />
                <span>{savingPlan ? 'Saving…' : 'Save Plan'}</span>
              </button>
            </div>
          </div>

          <div class="inline-plan-grid" class:split={planEditSplit}>
            <textarea
              class="inline-plan-textarea"
              bind:value={planDraft}
              rows="14"
              aria-label="Edit Plan markdown"
              onkeydown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
                  e.preventDefault();
                  void savePlanEdit();
                } else if (e.key === 'Escape') {
                  e.stopPropagation();
                  cancelPlanEdit();
                }
              }}
            ></textarea>
            {#if planEditSplit}
              <div class="inline-plan-preview">
                <MessageMarkdown
                  messageId={`plan-inline-preview-${decision.id}`}
                  content={planDraft}
                  suppressArtifactIds={planSuppressedArtifactIds}
                />
              </div>
            {/if}
          </div>
        </div>
      {:else}
        <OrchestratorPlanDocument
          bind:this={planDocRef}
          decisionId={decision.id}
          headerTitle={decision.title}
          currentMarkdown={effectivePlanMarkdown}
          previousMarkdown={previousPlanMarkdown}
          {docDiff}
          revisionVersion={displayPlanVersion}
          previousVersionNumber={planRevision?.previousVersion ?? null}
          artifactId={primaryPlanArtifact?.id ?? null}
          questions={planQuestions}
          {questionSectionMap}
          initialScrollSectionId={pendingScrollSectionId}
          intro={fromReplies}
          sectioned={true}
          suppressArtifactIds={planSuppressedArtifactIds}
          highlightQuotes={planHighlightQuotes}
          onJumpToQuestion={hasStepper ? jumpToQuestionIndex : undefined}
          onInitialScrollHandled={() => {
            pendingScrollSectionId = null;
          }}
          onCompareChange={(active) => {
            comparingPlan = active;
          }}
        />
      {/if}

      {#if !hasStepper}
        {@render stage2BuildModelToggle()}
      {/if}
    {:else if activeQuestion && activeQuestionAnswer}
      <!-- Steps 1..N: Focused single Decision step with compact collapsible anchored Plan excerpt -->
      {@const isOther = activeQuestionAnswer.optionId === OTHER_OPTION_ID}
      {@const hasNote = stepNoteValue.trim().length > 0 || activeQuestionFiles.length > 0}
      {@const excerptExpanded = excerptExpandedByQuestionId[activeQuestion.id] ?? true}

      <div class="card-copy">
        <div class="step-eyebrow-row">
          <span class="step-eyebrow">
            Decision {activeQuestionIndex + 1} of {planQuestions.length}
          </span>
          <div class="eyebrow-tags">
            {#if activeAppliedFeedback}
              <span class="applied-pill" title={stripStatusRefs(activeAppliedFeedback)}>
                <Check size={10} aria-hidden="true" />
                Applied from chat
              </span>
            {/if}
            {#if hasNote}
              <span class="note-queued-tag">Note queued</span>
            {/if}
          </div>
        </div>
        <h2 id={titleId} class="card-title selectable"><IssueLinkedText text={activeQuestion.prompt} status /></h2>
      </div>

      {#if activeAnchoredSection}
        <div class="anchored-context">
          <div class="anchored-context-bar">
            <button
              type="button"
              class="anchored-toggle"
              aria-expanded={excerptExpanded}
              onclick={() => toggleExcerpt(activeQuestion.id)}
            >
              {#if excerptExpanded}
                <ChevronDown size={13} class="anchored-chevron" aria-hidden="true" />
              {:else}
                <ChevronRight size={13} class="anchored-chevron" aria-hidden="true" />
              {/if}
              <span class="anchored-kicker">Plan section</span>
              <span class="meta-sep" aria-hidden="true">·</span>
              <span class="anchored-heading">{stripStatusRefs(activeAnchoredSection.heading)}</span>
            </button>

            <button
              type="button"
              class="ghost-link-btn"
              title={`Jump to "${stripStatusRefs(activeAnchoredSection.heading)}" in the Plan`}
              onclick={() => viewSectionInPlan(activeAnchoredSection.id)}
            >
              <span>View in Plan</span>
              <ArrowUpRight size={11} aria-hidden="true" />
            </button>
          </div>

          {#if excerptExpanded}
            <div class="anchored-body selectable">
              <MessageMarkdown
                content={activeAnchoredSection.rawBody}
                messageId={`plan-excerpt-${decision.id}-${activeQuestion.id}`}
              />
            </div>
          {:else if activeSectionPreview}
            <button
              type="button"
              class="anchored-preview"
              onclick={() => toggleExcerpt(activeQuestion.id)}
            >
              {activeSectionPreview}
            </button>
          {/if}
        </div>
      {/if}

      {#if !isDocumentFirstPlan && effectiveArtifacts.length > 0}
        <InlineArtifactStage
          {task}
          resetKey={decision.id}
          artifacts={effectiveArtifacts}
          hiddenArtifactCount={curated.hiddenCount}
          onExpand={onExpandArtifact}
          onOpenAllArtifacts={task && onOpenAllArtifacts
            ? () => onOpenAllArtifacts?.(task.id)
            : undefined}
        />
      {/if}

      <div class="radio-list" role="radiogroup" aria-label={stripStatusRefs(activeQuestion.prompt)}>
        {#each activeQuestion.options as opt (opt.id)}
          {@const selected = activeQuestionAnswer.optionId === opt.id}
          <button
            type="button"
            role="radio"
            aria-checked={selected}
            class="radio-opt"
            class:selected
            class:applied-flash={flashOptionId === opt.id}
            disabled={busy}
            onclick={() => pickQuestionOption(activeQuestion.id, opt.id)}
          >
            <span class="radio-circle" aria-hidden="true"></span>
            <span class="radio-copy selectable">
              <span class="radio-top">
                <span class="radio-label"><IssueLinkedText text={opt.label} status interactive={false} /></span>
                {#if opt.recommended}
                  <span class="rec-tag">Recommended</span>
                {/if}
              </span>
              {#if opt.description}
                <span class="radio-desc"><IssueLinkedText text={opt.description} status interactive={false} /></span>
              {/if}
            </span>
          </button>
        {/each}

        {#if activeQuestion.allow_custom !== false}
          <button
            type="button"
            role="radio"
            aria-checked={isOther}
            class="radio-opt"
            class:selected={isOther}
            class:applied-flash={flashOptionId === OTHER_OPTION_ID}
            disabled={busy}
            onclick={() => pickQuestionOption(activeQuestion.id, OTHER_OPTION_ID)}
          >
            <span class="radio-circle" aria-hidden="true"></span>
            <span class="radio-copy">
              <span class="radio-top">
                <span class="radio-label">Something else</span>
              </span>
              <span class="radio-desc">Write custom direction for this decision below.</span>
            </span>
          </button>
        {/if}
      </div>

      {#key `${decision.id}:${activeQuestion.id}:${isOther}`}
        <OrchestratorFollowupInput
          bind:this={stepNoteRef}
          id={`step-note-${decision.id}-${activeQuestion.id}`}
          draftKey={planQuestionDraftKey(decision.id, activeQuestion.id)}
          bind:value={() => stepNoteValue, setStepNote}
          variant="note"
          showSend={false}
          submitOn="mod-enter"
          submitWhileUploading
          ariaLabel={isOther
            ? `Custom answer for ${stripStatusRefs(activeQuestion.prompt)}`
            : `Optional note for ${stripStatusRefs(activeQuestion.prompt)}`}
          placeholder={isOther
            ? 'Write your custom answer for this decision…'
            : 'Add a note or nuance for this decision… (optional)'}
          disabled={busy}
          onSubmit={nextStep}
        />
      {/key}
    {:else if isPlan}
      <!-- Final Step: Approve (flat hairline summary table of settled decisions) -->
      <div class="card-copy">
        <div class="step-eyebrow-row">
          <span class="step-eyebrow confirm">
            {#if hasSubDecisions}
              Ready to approve · {planQuestions.length}
              {planQuestions.length === 1 ? 'decision' : 'decisions'} settled
            {:else}
              Plan ready for review
            {/if}
          </span>
          {#if isDocumentFirstPlan && hasStepper}
            <button type="button" class="ghost-link-btn" onclick={() => jumpToStep(0)}>
              <FileText size={11} aria-hidden="true" />
              <span>Re-read Plan</span>
            </button>
          {/if}
        </div>
        <h2 id={titleId} class="card-title selectable"><IssueLinkedText text={decision.title} /></h2>
        {#if decision.summary && decision.summary.trim()}
          {@render summaryBody()}
        {:else if decision.question && decision.question.trim()}
          <p class="card-question selectable"><IssueLinkedText text={decision.question} status /></p>
        {/if}
      </div>

      {#if !isDocumentFirstPlan}
        {@render fromReplies()}
      {/if}

      {#if !isDocumentFirstPlan && showEffectiveInlineStage}
        <InlineArtifactStage
          {task}
          resetKey={decision.id}
          artifacts={effectiveArtifacts}
          hiddenArtifactCount={curated.hiddenCount}
          {explainerStatus}
          onRetryExplainer={() => void orchestratorStore.retryPlanExplainer(decision.id)}
          onExpand={onExpandArtifact}
          onOpenAllArtifacts={task && onOpenAllArtifacts
            ? () => onOpenAllArtifacts?.(task.id)
            : undefined}
        />
      {/if}

      {#if hasSubDecisions}
        <section class="settled-section" aria-label="Settled decisions summary">
          <div class="settled-head">
            <span>Settled decisions</span>
            <span class="settled-hint">Click any row to change</span>
          </div>
          <div class="settled-list">
            {#each planQuestions as q, idx (q.id)}
              {@const entry = planAnswers[q.id]}
              {@const note = entry?.optionId !== OTHER_OPTION_ID ? entry?.note?.trim() : ''}
              {@const secHeading = sectionHeadingsByQuestionId[q.id] || q.section_heading?.trim() || ''}
              {@const files = filesByQuestionId[q.id] ?? []}
              {@const failedCount = store
                .getPendingAttachments(planQuestionDraftKey(decision.id, q.id))
                .filter((item) => item.error).length}
              <button
                type="button"
                class="settled-row"
                disabled={busy}
                onclick={() => jumpToQuestionIndex(idx)}
              >
                <span class="settled-copy">
                  <span class="settled-q">
                    <span>{idx + 1}. <IssueLinkedText text={q.prompt} status interactive={false} /></span>
                    {#if secHeading}
                      <span class="settled-sec">· {stripStatusRefs(secHeading)}</span>
                    {/if}
                  </span>
                  <span class="settled-a"><IssueLinkedText text={getSettledAnswerLabel(q, entry, files)} status interactive={false} /></span>
                  {#if note}
                    <span class="settled-note">Note: {stripStatusRefs(note)}</span>
                  {/if}
                  {#if files.length > 0}
                    <span class="settled-files">{files.length} {files.length === 1 ? 'file' : 'files'}</span>
                  {/if}
                  {#if failedCount > 0}
                    <span class="settled-failed">
                      {failedCount} {failedCount === 1 ? 'file' : 'files'} failed to upload
                    </span>
                  {/if}
                </span>
                <span class="settled-edit">Edit</span>
              </button>
            {/each}
          </div>
        </section>
      {:else if decision.options.length > 0}
        <div class="radio-list" role="radiogroup" aria-label="Plan options">
          {#each decision.options as opt (opt.id)}
            {@const selected = selectedOptionId === opt.id}
            <button
              type="button"
              role="radio"
              aria-checked={selected}
              class="radio-opt"
              class:selected
              class:applied-flash={flashOptionId === opt.id}
              disabled={busy}
              onclick={() => pickOption(opt.id)}
            >
              <span class="radio-circle" aria-hidden="true"></span>
              <span class="radio-copy selectable">
                <span class="radio-top">
                  <span class="radio-label"><IssueLinkedText text={opt.label} status interactive={false} /></span>
                  {#if opt.recommended}
                    <span class="rec-tag">Recommended</span>
                  {/if}
                </span>
                {#if opt.description}
                  <span class="radio-desc"><IssueLinkedText text={opt.description} status interactive={false} /></span>
                {/if}
              </span>
            </button>
          {/each}
        </div>
      {/if}

      {@render stage2BuildModelToggle()}
    {:else}
      <!-- Standalone Mid-Flight Decision Card (flat Linear-style rows & hairlines) -->
      <div class="card-copy">
        <div class="step-eyebrow-row">
          <div class="eyebrow-tags">
            <span class="step-eyebrow standalone">Mid-flight decision</span>
            {#if activeAppliedFeedback}
              <span class="applied-pill" title={stripStatusRefs(activeAppliedFeedback)}>
                <Check size={10} aria-hidden="true" />
                Applied from chat
              </span>
            {/if}
          </div>
          <button
            type="button"
            class="discuss-toggle"
            class:open={decisionChatOpen}
            aria-pressed={decisionChatOpen}
            title="Open full-card chat for this decision"
            onclick={() => (decisionChatOpen = true)}
          >
            <MessageSquare size={12} aria-hidden="true" />
            <span>Discuss</span>
            {#if activeScopeMessages.length > 0}
              <span class="discuss-count">{activeScopeMessages.length}</span>
            {/if}
          </button>
        </div>
        <h2 id={titleId} class="card-title selectable"><IssueLinkedText text={decision.title} /></h2>
        <p class="card-question selectable"><IssueLinkedText text={decision.question} status /></p>
        {#if decision.summary && decision.summary.trim() !== decision.question.trim()}
          {@render summaryBody()}
        {/if}
      </div>

      {#if effectiveArtifacts.length > 0}
        <InlineArtifactStage
          {task}
          resetKey={decision.id}
          artifacts={effectiveArtifacts}
          hiddenArtifactCount={curated.hiddenCount}
          onExpand={onExpandArtifact}
          onOpenAllArtifacts={task && onOpenAllArtifacts
            ? () => onOpenAllArtifacts?.(task.id)
            : undefined}
        />
      {/if}

      {#if decision.options.length > 0}
        <div class="radio-list" role="radiogroup" aria-label="Decision options">
          {#each decision.options as opt (opt.id)}
            {@const selected = selectedOptionId === opt.id}
            <button
              type="button"
              role="radio"
              aria-checked={selected}
              class="radio-opt"
              class:selected
              class:applied-flash={flashOptionId === opt.id}
              disabled={busy}
              onclick={() => pickOption(opt.id)}
            >
              <span class="radio-circle" aria-hidden="true"></span>
              <span class="radio-copy selectable">
                <span class="radio-top">
                  <span class="radio-label"><IssueLinkedText text={opt.label} status interactive={false} /></span>
                  {#if opt.recommended}
                    <span class="rec-tag">Recommended</span>
                  {/if}
                </span>
                {#if opt.description}
                  <span class="radio-desc"><IssueLinkedText text={opt.description} status interactive={false} /></span>
                {/if}
              </span>
            </button>
          {/each}

          <button
            type="button"
            role="radio"
            aria-checked={selectedOptionId === OTHER_OPTION_ID}
            class="radio-opt"
            class:selected={selectedOptionId === OTHER_OPTION_ID}
            class:applied-flash={flashOptionId === OTHER_OPTION_ID}
            disabled={busy}
            onclick={() => pickOption(OTHER_OPTION_ID)}
          >
            <span class="radio-circle" aria-hidden="true"></span>
            <span class="radio-copy">
              <span class="radio-top">
                <span class="radio-label">Something else</span>
              </span>
              <span class="radio-desc">Write custom direction below to resume this thread.</span>
            </span>
          </button>
        </div>
      {/if}

      <OrchestratorFollowupInput
        bind:this={followupInputRef}
        id={inputId}
        draftKey={followupDraftKey}
        bind:value={() => noteDraft, (value) => patchDraft({ note: value })}
        flat={true}
        ariaLabel={`Additional guidance for ${stripStatusRefs(decision.title)}`}
        placeholder={selectedOption
          ? 'Anything to add? (optional nuance, pasted image, or quote)'
          : 'Write your decision or guidance…'}
        disabled={busy}
        {busy}
        sendLabel={holding ? 'Hold card' : selectedOption ? 'Confirm choice' : 'Send decision'}
        onSubmit={() => void confirmPrimary()}
      />
    {/if}
  </div>

  <div class="sorting-live" aria-live="polite">
    {#if sorting}
      <div class="sorting-row">
        <Spinner size={11} />
        <span>Sorting your note into replies</span>
      </div>
    {/if}
  </div>

  {#if isPlan && !activeQuestion}
    <div class="plan-note-dock">
      <OrchestratorFollowupInput
        bind:this={followupInputRef}
        id={inputId}
        draftKey={followupDraftKey}
        bind:value={() => noteDraft, (value) => patchDraft({ note: value })}
        variant="note"
        ariaLabel={`Revisions or guidance for ${stripStatusRefs(decision.title)}`}
        placeholder={planComposerPlaceholder}
        disabled={busy}
        {busy}
        sendLabel={holding ? 'Hold card' : reviseButtonLabel}
        sendDisabled={anyFollowupUploading}
        onSubmit={submitFromPlanComposer}
      />
    </div>
  {/if}

  {#if holding}
    <HoldBar {hold} />
  {/if}

  {#if confirmUnmergedApprove && unmergedSideChats.length > 0}
    <div class="unmerged-approve-bar" role="alertdialog" aria-label="Unmerged side-chat edits">
      <span class="unmerged-approve-text">
        {unmergedSideChats.length} side {unmergedSideChats.length === 1 ? 'chat has' : 'chats have'} unmerged edits
      </span>
      <div class="unmerged-approve-actions">
        <Button
          size="xs"
          variant="ghost"
          disabled={mergingAllSideChats || busy}
          onclick={() => (confirmUnmergedApprove = false)}
        >
          Cancel
        </Button>
        <Button
          size="xs"
          variant="secondary"
          disabled={mergingAllSideChats || busy}
          onclick={() => void submitPlan('approve', undefined, true)}
        >
          Approve base plan
        </Button>
        <Button
          size="xs"
          variant="primary"
          loading={mergingAllSideChats}
          disabled={busy}
          onclick={() => void mergeAllAndApprove()}
        >
          Merge all &amp; approve
        </Button>
      </div>
    </div>
  {/if}

  <footer class="card-foot">
    <div class="foot-group">
      <Button size="sm" variant="ghost" disabled={busy} onclick={() => void dismissSecondary()}>
        {isPlan ? 'Dismiss plan' : 'Dismiss'}
        <kbd class="card-kbd">{modKey}2</kbd>
      </Button>
      {#if hasStepper && safeStepIndex > 0}
        <Button size="sm" variant="ghost" disabled={busy} onclick={prevStep}>
          <ArrowLeft size={12} aria-hidden="true" />
          Back
        </Button>
      {/if}
      {#if task && curated.totalCount > 0 && onOpenAllArtifacts}
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          title="Inspect every artifact produced by this thread"
          onclick={() => onOpenAllArtifacts?.(task.id)}
        >
          <Layers size={12} aria-hidden="true" />
          Artifacts ({curated.totalCount})
        </Button>
      {/if}
    </div>

    <div class="foot-group">
      {#if activeStep?.kind === 'plan' && returnToDecisionStep !== null && returnToDecisionLabel}
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          onclick={() => jumpToStep(returnToDecisionStep!)}
        >
          Return to {returnToDecisionLabel}
          <ArrowRight size={12} aria-hidden="true" />
        </Button>
      {/if}
      {#if holding}
        <Button
          size="sm"
          variant="secondary"
          loading={submitting}
          disabled={busy || anyFollowupUploading}
          title="Send this to the agent instead of holding the card"
          onclick={() => void (isPlan ? submitPlan('revise') : sendAnswer())}
        >
          Send as a note
        </Button>
        <Button
          size="sm"
          variant="primary"
          loading={hold.busy}
          disabled={busy}
          onclick={() => void holdCard()}
        >
          Hold card
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      {:else}
        {#if isPlan && queuedSectionNotesCount > 0}
          <Button
            size="sm"
            variant="secondary"
            loading={busy && busyAction === 'revise'}
            disabled={busy || anyFollowupUploading}
            title="Send notes & feedback to revise the plan read-only without starting code edits"
            onclick={() => void submitPlan('revise')}
          >
            <MessageSquare size={12} aria-hidden="true" />
            {reviseButtonLabel}
          </Button>
        {/if}
        {#if activeStep?.kind === 'plan'}
          <Button size="sm" variant="primary" disabled={busy} onclick={nextStep}>
            Start Decisions
            <ArrowRight size={12} aria-hidden="true" />
            <kbd class="card-kbd on-primary">{modKey}1</kbd>
          </Button>
        {:else if activeStep?.kind === 'decision'}
          <Button
            size="sm"
            variant="primary"
            disabled={!canAdvanceSubStep || busy}
            onclick={nextStep}
          >
            {isLastDecisionStep ? 'Review & Approve' : 'Next decision'}
            <ArrowRight size={12} aria-hidden="true" />
            <kbd class="card-kbd on-primary">{modKey}1</kbd>
          </Button>
        {:else if isPlan}
          <Button
            size="sm"
            variant="primary"
            loading={busy && busyAction === 'approve'}
            disabled={!canConfirm}
            title={openReplies.length > 0
              ? 'Open replies will be closed. Waiting changes are included in the build.'
              : willPromoteWorktree
                ? 'Approve the plan, promote this thread into an isolated git worktree, and start building'
                : 'Approve the plan and start building in the repository checkout'}
            onclick={() => void submitPlan('approve')}
          >
            <Check size={12} aria-hidden="true" />
            Approve &amp; Build
            <kbd class="card-kbd on-primary">{modKey}1</kbd>
          </Button>
        {:else}
          <Button
            size="sm"
            variant="primary"
            loading={busy && busyAction === 'approve'}
            disabled={!canConfirm}
            onclick={() => void confirmPrimary()}
          >
            {selectedOption ? 'Confirm choice' : 'Send decision'}
            <kbd class="card-kbd on-primary">{modKey}1</kbd>
          </Button>
        {/if}
      {/if}
    </div>
  </footer>
  </div>
  {#if sideChatOpen && activeSideChat}
    <aside class="plan-side-chat" aria-label="Plan side chat">
      <PlanSideChatPane
        tabs={sideChats}
        sideChat={activeSideChat}
        taskModel={task?.model ?? null}
        onSelectTab={(chatId) => {
          viewingBasePlan = false;
          orchestratorStore.selectPlanSideChat(decision.id, chatId);
        }}
        onClose={() => orchestratorStore.closePlanSideChat(decision.id)}
        onJumpToHighlight={() =>
          void jumpToSideChatPassage(activeSideChat.section_heading, activeSideChat.highlight_text)}
        onLiveEdit={handleSideChatLiveEdit}
        onMerged={() => {
          viewingBasePlan = false;
        }}
      />
    </aside>
  {/if}
  </div>
  {/if}
</article>

<style>
  .deck-card {
    position: relative;
    z-index: 2;
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    width: 100%;
    min-height: 0;
    max-height: 100%;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: 0 2px 14px rgba(0, 0, 0, 0.16);
    overflow: hidden;
  }

  .card-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 22px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .card-head-left {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    min-width: 0;
    font-size: var(--text-xs);
  }

  .kind-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .kind-label.plan {
    color: var(--success);
  }

  .kind-label.decision {
    color: var(--warning);
  }

  .kind-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
  }

  .kind-dot.plan {
    background: var(--success);
  }

  .kind-dot.warn {
    background: var(--warning);
  }

  .meta-sep {
    color: var(--border-medium);
    user-select: none;
  }

  .card-thread-name {
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-item {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .meta-item.issue-key {
    color: var(--text-primary);
    font-weight: 600;
  }

  .meta-item.internal-ticket-key {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .meta-item.mono {
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .meta-item.accent {
    color: var(--accent-text);
    font-weight: 600;
  }

  .meta-model-flag {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    margin: -1px -4px;
    border: 1px solid transparent;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .meta-model-flag :global(.meta-flag-icon) {
    opacity: 0.45;
    transition:
      opacity var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .meta-model-flag:hover,
  .meta-model-flag:focus-visible {
    border-color: var(--border-subtle);
    background: var(--bg-surface-hover);
    color: var(--text-primary);
    outline: none;
  }

  .meta-model-flag:focus-visible {
    box-shadow: 0 0 0 2px var(--focus-ring);
  }

  .meta-model-flag:hover :global(.meta-flag-icon),
  .meta-model-flag:focus-visible :global(.meta-flag-icon),
  .meta-model-flag.flagged :global(.meta-flag-icon) {
    opacity: 1;
    color: var(--roger-amber);
  }

  .meta-model-flag.flagged {
    color: var(--roger-amber);
  }

  .card-head-right {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .deck-pos {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .deck-pos.confirm {
    color: var(--success);
  }

  /* Flat Linear-style breadcrumb stepper */
  .plan-stepper {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 0 22px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .stepper-crumbs {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    margin-bottom: -1px;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }

  .stepper-crumbs::-webkit-scrollbar {
    display: none;
  }

  .discuss-toggle {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .discuss-toggle:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .discuss-toggle.open {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .discuss-toggle:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .discuss-count {
    padding: 0 5px;
    border-radius: 999px;
    background: var(--bg-selected);
    font-family: var(--font-mono);
    font-size: 10.5px;
    line-height: 1.45;
  }

  .discuss-toggle.open .discuss-count {
    background: color-mix(in srgb, var(--accent-color) 28%, transparent);
    color: var(--text-strong);
  }

  .step-crumb {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: 0 0 auto;
    padding: 9px 6px;
    border: none;
    border-bottom: 1.5px solid transparent;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .step-crumb:hover {
    color: var(--text-primary);
  }

  .step-crumb.done {
    color: var(--text-secondary);
  }

  .step-crumb.active {
    color: var(--text-strong);
    font-weight: 600;
    border-bottom-color: var(--accent-color);
  }

  .step-crumb :global(.step-check) {
    color: var(--success);
  }

  .step-crumb:focus-visible,
  .ghost-link-btn:focus-visible,
  .anchored-toggle:focus-visible,
  .anchored-preview:focus-visible,
  .radio-opt:focus-visible,
  .settled-row:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .step-sep {
    color: var(--border-medium);
    font-size: var(--text-xs);
    padding: 0 2px;
    user-select: none;
  }

  .plan-replies-home,
  .plan-replies-label,
  .plan-replies-waiting {
    flex: none;
  }

  .plan-replies-label,
  .plan-replies-waiting {
    color: var(--text-muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .plan-replies-list {
    flex: 1;
  }

  .reply-crumb-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: none;
    background: var(--warning);
  }

  .reply-crumb-dot.failed {
    background: var(--danger);
  }

  .reply-crumb-dot.ready {
    background: var(--accent-text);
  }

  .reply-crumb-title {
    max-width: 18ch;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .card-body {
    flex: 1;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    padding: 20px 22px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .plan-doc-top {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .plan-doc-title-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .plan-doc-actions {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .inline-plan-editor {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-chat);
    overflow: hidden;
  }

  .inline-plan-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 7px 10px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
  }

  .inline-plan-label {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
  }

  .inline-plan-acts {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .inline-plan-save {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 4px 10px;
    border: none;
    border-radius: var(--radius-sm);
    background: var(--accent-color);
    color: var(--text-on-accent);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
  }

  .inline-plan-save:disabled {
    opacity: 0.48;
    cursor: default;
  }

  .inline-plan-grid {
    display: grid;
    grid-template-columns: 1fr;
    min-height: 280px;
    max-height: 460px;
  }

  .inline-plan-grid.split {
    grid-template-columns: 1fr 1fr;
  }

  .inline-plan-textarea {
    width: 100%;
    min-height: 280px;
    max-height: 460px;
    border: none;
    resize: vertical;
    padding: 12px 14px;
    background: var(--bg-chat);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.6;
    outline: none;
  }

  .inline-plan-preview {
    padding: 12px 16px;
    overflow-y: auto;
    border-left: 1px solid var(--border-subtle);
    max-height: 460px;
  }

  .ghost-link-btn.active-pill {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .ghost-link-btn {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .ghost-link-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .card-copy {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .step-eyebrow-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
  }

  .step-eyebrow {
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--accent-text);
  }

  .step-eyebrow.standalone {
    color: var(--warning);
  }

  .step-eyebrow.confirm {
    color: var(--success);
  }

  .eyebrow-tags {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .applied-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border: 1px solid var(--success-border);
    border-radius: 999px;
    background: var(--success-soft);
    color: var(--success);
    font-size: 11px;
    font-weight: 500;
  }

  .note-queued-tag {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--warning);
  }

  .card-title {
    margin: 0;
    color: var(--text-strong);
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.018em;
    line-height: 1.32;
  }

  .card-question {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-base);
    line-height: 1.55;
  }

  /* Compact collapsible anchored Plan section excerpt (flat hairline strip, zero card box) */
  .anchored-context {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    padding: 8px 0;
    gap: 6px;
  }

  .anchored-context-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .anchored-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    padding: 2px 4px 2px 0;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    cursor: pointer;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .anchored-toggle:hover {
    color: var(--text-strong);
  }

  .anchored-toggle :global(.anchored-chevron) {
    flex: 0 0 auto;
    color: var(--text-muted);
  }

  .anchored-kicker {
    color: var(--text-muted);
    font-weight: 500;
    flex: 0 0 auto;
  }

  .anchored-heading {
    color: var(--text-primary);
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .anchored-preview {
    padding: 0 0 2px 18px;
    border: none;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    line-height: 1.5;
    text-align: left;
    cursor: pointer;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .anchored-preview:hover {
    color: var(--text-secondary);
  }

  .anchored-body {
    padding: 4px 0 4px 18px;
    max-height: 220px;
    overflow-y: auto;
    font-size: var(--text-sm);
    line-height: 1.55;
    color: var(--text-secondary);
  }

  /* Flat Linear-style radio list: hairline-divided rows, zero nested option cards */
  .radio-list {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    margin: 0 -22px;
  }

  .radio-opt {
    display: flex;
    align-items: flex-start;
    gap: 11px;
    width: 100%;
    padding: 12px 22px;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .radio-opt + .radio-opt {
    border-top: 1px solid var(--border-subtle);
  }

  .radio-opt:hover:not(:disabled) {
    background: var(--bg-surface-hover);
  }

  .radio-opt.selected {
    background: color-mix(in srgb, var(--accent-soft) 45%, transparent);
  }

  .radio-opt.applied-flash {
    background: var(--success-soft);
  }

  .radio-circle {
    width: 15px;
    height: 15px;
    margin-top: 2px;
    flex: 0 0 auto;
    border-radius: 50%;
    border: 1.5px solid var(--border-medium);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: border-color var(--dur-fast) var(--ease-out);
  }

  .radio-opt.selected .radio-circle {
    border-color: var(--accent-text);
  }

  .radio-opt.selected .radio-circle::after {
    content: '';
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent-text);
  }

  .radio-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .radio-top {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 8px;
  }

  .radio-label {
    color: var(--text-strong);
    font-size: var(--text-base);
    font-weight: 500;
  }

  .radio-opt.selected .radio-label {
    font-weight: 600;
  }

  .rec-tag {
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--accent-text);
  }

  .radio-desc {
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  /* Flat hairline settled decisions summary table on Approve step */
  .settled-section {
    display: flex;
    flex-direction: column;
  }

  .settled-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 0 0 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .settled-hint {
    font-weight: 400;
  }

  .settled-list {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    margin: 0 -22px;
  }

  .settled-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
    width: 100%;
    padding: 11px 22px;
    border: none;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .settled-row + .settled-row {
    border-top: 1px solid var(--border-subtle);
  }

  .settled-row:hover:not(:disabled) {
    background: var(--bg-surface-hover);
  }

  .settled-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .settled-q {
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .settled-sec {
    margin-left: 4px;
    color: var(--text-muted);
    opacity: 0.8;
  }

  .settled-a {
    color: var(--text-strong);
    font-size: var(--text-base);
    font-weight: 500;
    line-height: 1.38;
  }

  .settled-note {
    color: var(--warning);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .settled-files {
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .settled-failed {
    color: var(--danger);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .settled-edit {
    flex: 0 0 auto;
    margin-top: 2px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .settled-row:hover:not(:disabled) .settled-edit {
    color: var(--accent-text);
  }

  /* Flat hairline per-plan Stage-2 build model opt-in row */
  .build-model-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    margin: 0 -22px;
    padding: 11px 22px;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .build-model-row.active {
    background: var(--bg-surface-hover);
  }

  .build-model-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .build-model-top {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .build-model-title {
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 500;
    line-height: 1.35;
  }

  .build-model-desc {
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .sorting-live {
    flex: 0 0 auto;
  }

  .sorting-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 22px;
    border-top: 1px solid var(--border-subtle);
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .from-replies {
    padding: 16px 0 4px;
  }

  .from-replies-title {
    margin: 0 0 6px;
    color: var(--text-strong);
    font-size: var(--text-md);
    font-weight: 600;
    letter-spacing: -0.012em;
  }

  .from-replies-list {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--text-sm);
  }

  .from-replies-row {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 8px 0;
  }

  .from-replies-row + .from-replies-row {
    border-top: 1px solid var(--border-subtle);
  }

  .from-replies-name {
    flex: 1;
    min-width: 0;
    color: var(--text-primary);
  }

  .from-replies-row.dismissed .from-replies-name {
    color: var(--text-secondary);
  }

  .from-replies-status {
    flex: none;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .from-replies-status.applied {
    color: var(--success);
  }

  .plan-note-dock {
    flex: 0 0 auto;
    padding: 8px 22px 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 22px;
    border-top: 1px solid var(--border-subtle);
  }

  .foot-group {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .foot-group:last-child {
    margin-left: auto;
  }

  .card-kbd {
    margin-left: 5px;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-selected);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 500;
    opacity: 0.85;
  }

  .card-kbd.on-primary {
    background: color-mix(in srgb, var(--text-on-accent) 18%, transparent);
  }

  .plan-split-layout {
    display: flex;
    flex: 1 1 auto;
    min-height: 0;
    overflow: hidden;
    container-type: inline-size;
  }

  .plan-split-main {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .plan-side-chat {
    width: clamp(350px, 38%, 450px);
    flex: none;
    border-left: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .branch-pill {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 3px 4px 3px 9px;
    border: 1px solid var(--warning-border);
    border-radius: 999px;
    background: var(--warning-soft);
    color: var(--text-primary);
    font-size: 11px;
    font-weight: 500;
    white-space: nowrap;
  }

  .branch-pill.inline {
    align-self: flex-start;
  }

  .branch-dot {
    width: 6px;
    height: 6px;
    flex: none;
    border-radius: 50%;
    background: var(--roger-amber);
  }

  .branch-toggle-btn {
    padding: 1px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
  }

  .branch-toggle-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .branch-toggle-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .unmerged-approve-bar {
    flex: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 9px 22px;
    background: var(--warning-soft);
    border-top: 1px solid var(--warning-border);
  }

  .unmerged-approve-text {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-primary);
  }

  .unmerged-approve-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  @container (max-width: 780px) {
    .plan-split-layout.split-open .plan-split-main {
      display: none;
    }

    .plan-split-layout.split-open .plan-side-chat {
      width: 100%;
      border-left: none;
    }
  }
</style>
