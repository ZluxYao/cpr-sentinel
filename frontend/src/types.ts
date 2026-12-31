export interface Filter { plan: string; plans: string[]; status: string; group: string; groups: string[]; keyword: string }
export type TriggerCode = number | string
export type AudioSignal = 'too_short' | 'accepted' | 'unsupported' | 'not_detected'
export type DetectionMethod = 'fingerprint' | 'audio' | 'top_p' | 'probe'
export const detectionMethodLabels: Record<DetectionMethod, string> = {
  fingerprint: '指纹检测', audio: '音频检测', top_p: 'top_p 检测', probe: '题库检测'
}
export type ProbeMatchMode = 'number' | 'contains' | 'exact' | 'regex'
export type ProbeRole = 'verdict' | 'observe'
export interface ProbeCase {
  id: string; name: string; enabled: boolean; role: ProbeRole
  prompt: string; expected: string; matchMode: ProbeMatchMode
  model?: string; reasoningEffort?: string
}
export interface ProbeCaseResult {
  caseId: string; caseName: string; role: ProbeRole; model: string
  passed: boolean; error?: string | null; answerPreview: string; elapsedMs: number; at: number
}
export interface TimelineConfig {
  tolerantErrors: number; recoverRuns: number; streakIgnoreHours: number
}
export type LifecyclePhase = 'normal' | 'degraded' | 'recovering'
export interface RecoveryConfig {
  enabled: boolean; observeHours: number; minPassRounds: number; observeTolerantErrors: number
  autoEnableOnRestore: boolean; autoRestoreGroup: boolean
}
export interface RecoveryState {
  phase: LifecyclePhase; enteredAt?: number | null; passRounds: number; errorBlips: number; lastRestoredAt?: number | null
}
export interface SubscriptionCache {
  expiresAt?: string | null; willRenew?: boolean | null; billingPeriod?: string | null; billingCurrency?: string | null; checkedAt: number
}
export interface NamingTier { code: string; label: string }
export interface NamingConfig {
  enabled: boolean; format: string; normalCode: string; recoveringCode: string; degradedCode: string
  tiers: Record<string, NamingTier>
}
export interface WeightConfig {
  defaultWeight: number
  tiers: Record<string, number>
}
export type FastModeTier = 'default' | 'fast' | 'ultrafast' | 'disabled'
export interface FastModeConfig {
  enabled: boolean
  defaultMode: FastModeTier
  tiers: Record<string, FastModeTier>
  accounts?: Record<string, FastModeTier>
}
export type TodayUsageMode = 'real' | 'all' | 'test'
export interface QuotaEstimateConfig {
  enabled: boolean; expiryWarnDays: number; estimateFromUsage: boolean
  useLimit?: boolean; countBy?: 'verdict' | 'group'
  todayUsageMode?: TodayUsageMode
  planQuota: Record<string, number>
}
export interface WeComDigestSlot {
  id: string
  name: string
  enabled: boolean
  kind: 'daily' | 'interval'
  time: string
  intervalMinutes: number
  usageWindow: 'yesterday' | 'today'
  reportMode: 'brief' | 'standard' | 'custom'
  customTemplate?: string
}
export interface WeComConfig {
  enabled: boolean
  webhookUrl: string
  notifyOnDegraded: boolean
  notifyOnRecovering: boolean
  notifyOnRestored: boolean
  digestEnabled: boolean
  digestKind: 'daily' | 'interval'
  digestTime: string
  digestIntervalMinutes: number
  digestTimezone: string
  reportMode: 'brief' | 'standard' | 'custom'
  briefTemplate?: string
  standardTemplate?: string
  customTemplate: string
  expiringDays: number
  upgradeStreakDays: number
  digestSchedules?: WeComDigestSlot[]
}
export interface WeComState {
  nextDigestDue?: number | null
  scheduleDues?: Record<string, number>
  lastDigestAt?: number | null
  lastEventAt?: number | null
  lastError?: string | null
  sentTotal: number
}
export interface WeComPreview {
  markdown: string
  vars: Record<string, string>
  presets: { brief: string; standard: string }
  state: WeComState
}
export interface ProbeBar {
  at: number; outcome: 'pass' | 'fail' | 'error'; model?: string; elapsedMs: number; preview?: string; jobId?: string
}
export interface ProbeBarSeries {
  key: string; name: string; items: ProbeBar[]
}
export interface TimelineSegment {
  state: 'normal' | 'degraded'; start: number; end?: number | null; last: number; rounds: number; blips: number
}
export interface TimelinePending {
  state: 'normal' | 'degraded'; count: number; need: number
}
export interface AccountHealthView {
  currentState: 'normal' | 'degraded' | 'unknown'
  stateSince?: number | null
  streakSince?: number | null
  blips: number
  pending?: TimelinePending | null
  suitePassed?: number | null
  suiteTotal?: number | null
  lastAt?: number | null
  bars: ProbeBarSeries[]
  recentSegments: TimelineSegment[]
  recovery?: RecoveryState
  subscription?: SubscriptionCache | null
  renewOverride?: boolean | null
  regionOverride?: string | null
}
export interface AccountTimelineDetail {
  accountId: string
  currentState: 'normal' | 'degraded' | 'unknown'
  stateSince?: number | null
  streakSince?: number | null
  blips: number
  pending?: TimelinePending | null
  suitePassed?: number | null
  suiteTotal?: number | null
  lastAt?: number | null
  totalNormalMs: number
  totalDegradedMs: number
  normalRatio?: number | null
  switchCount: number
  segments: TimelineSegment[]
  bars: ProbeBarSeries[]
  recovery?: RecoveryState
  subscription?: SubscriptionCache | null
  renewOverride?: boolean | null
  regionOverride?: string | null
}
export interface HealthSnapshot {
  revision: number
  accounts: Record<string, AccountHealthView>
}
export type LifecycleStage = 'active' | 'archived'
export interface PlanStep { plan: string; at: number; source: string; note?: string }
export interface LifecycleEvent { at: number; kind: string; title: string; detail?: string }
export interface LifetimeOutput {
  migratedUsd: number; migratedTokens: number; migratedRequests: number
  cprUsd: number; cprTokens: number; cprRequests: number
  observedUsd: number; observedTokens: number; observedRequests: number
}
export interface BillingCycle {
  id: string
  plan: string
  region?: string
  startAt: number
  endAt: number
  cost?: number | null
  costCurrency: string
  outputUsd: number
  tokens: number
  requests: number
  succeededRequests: number
  failedRequests: number
  note?: string
  auto: boolean
  syncedAt?: number | null
}
export interface BillingCycleSummary extends BillingCycle {
  index: number
  costUsd?: number | null
  roiMultiple?: number | null
  netUsd?: number | null
  isCurrent: boolean
}
export interface DailyHealthCell {
  date: string
  label: string
  planType: string
  status: 'normal' | 'mixed' | 'degraded' | 'none'
  normalRuns: number
  degradedRuns: number
  usd: number
  requests: number
}
export interface MainlineSegment {
  state: 'normal' | 'degraded'
  start: number
  end?: number | null
  last: number
  rounds: number
  blips: number
  absorbedJitters: number
}
export interface PlanStageSummary {
  plan: string
  at: number
  end?: number | null
  durationMs: number
  outputUsd: number
  source: string
  note?: string
  isCurrent: boolean
}
export interface RangeStatsView {
  range: string
  startMs: number
  endMs: number
  usd: number
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  cacheWriteTokens: number
  totalTokens: number
  cacheHitRate?: number | null
  requests: number
  succeeded: number
  failed: number
  cancelled: number
  effectiveSuccessRate?: number | null
  totalSuccessRate?: number | null
  avgTtftMs?: number | null
  avgLatencyMs?: number | null
  errors: { e401: number; e403: number; e429: number; e503: number; e5xx: number; other: number }
  source: string
}
export interface RelatedProfileSummary {
  id: string
  accountName: string
  stage: LifecycleStage
  archiveReason?: string
  currentPlan: string
  survivalDays: number
  totalUsd: number
}
export interface LifecycleProfileView {
  id: string
  cprAccountId?: string | null
  upstreamAccountId?: string | null
  email?: string | null
  accountName: string
  provider: string
  stage: LifecycleStage
  currentPlan: string
  planHistory: PlanStep[]
  firstSeenAt: number
  lastSeenAt: number
  registeredAt?: number | null
  firstUsedAt?: number | null
  lastUsedAt?: number | null
  archivedAt?: number | null
  archiveReason?: string
  sourceBatch?: string
  notes?: string
  billingRegion?: string | null
  snapshotProxyName?: string
  snapshotGroups?: string[]
  monthlyCost?: number | null
  monthlyCostCurrency: string
  subscriptionExpiresAt?: string | null
  subscriptionWillRenew?: boolean | null
  billingPeriod?: string | null
  output: LifetimeOutput
  segments: TimelineSegment[]
  recentBars?: ProbeBar[]
  billingCycles?: BillingCycle[]
  events: LifecycleEvent[]
  totalUsd: number
  cprUsd: number
  totalTokens: number
  totalRequests: number
  totalNormalMs: number
  totalDegradedMs: number
  normalRatio?: number | null
  switchCount: number
  survivalDays: number
  activeDays: number
  currentHealthState: 'normal' | 'recovering' | 'degraded' | 'unknown'
  probePassRate?: number | null
  currentStreakMs: number
  lastDegradedAt?: number | null
  totalCostUsd: number
  overallRoi?: number | null
  currentCycle?: BillingCycleSummary | null
}
export interface LifecycleDetailResponse {
  profile: LifecycleProfileView
  dailyHealth: DailyHealthCell[]
  mergedSegments: MainlineSegment[]
  rawSegments: TimelineSegment[]
  planJourney: PlanStageSummary[]
  cycles: BillingCycleSummary[]
  rangeStats: RangeStatsView
  relatedProfiles: RelatedProfileSummary[]
  cnyPerUsd: number
}
export interface LifecycleReconcileStats {
  total: number
  active: number
  archived: number
  newlyArchived: number
  restoredActive: number
  mergedDuplicates: number
  createdActive: number
}
export interface LifecycleResponse {
  profiles: LifecycleProfileView[]
  summary: {
    total: number; active: number; archived: number
    totalOutputUsd: number; totalCostUsd?: number; overallRoi?: number | null
    totalTokens: number; totalRequests: number
    avgNormalRatio?: number | null
  }
  cnyPerUsd?: number
  reconcile?: LifecycleReconcileStats
}
export interface MigrationPreview {
  totalAccounts: number; matchedActive: number; archivedOnly: number
  probeCasesCount: number; totalMigratedUsd: number
  samples: { email?: string | null; accountName: string; upstreamAccountId?: string | null; matchedCprId?: string | null; migratedUsd: number; plan?: string | null }[]
}
// requestModel is the fingerprint model; probeModel is used by audio, top_p, and question-bank defaults.
export const detectionModel = (config: DetectionConfig, method: DetectionMethod) =>
  method === 'fingerprint' ? config.requestModel : (config.probeModel?.trim() || 'gpt-6.3-astra')
export const detectionMethodsOf = (config: DetectionConfig | null | undefined): DetectionMethod[] =>
  config?.detectionMethods?.length ? config.detectionMethods : [config?.detectionMethod ?? 'fingerprint']
export const usesDetectionMethod = (config: DetectionConfig, method: DetectionMethod) =>
  detectionMethodsOf(config).includes(method) || config.confirmationMethod === method
export interface PassiveRule {
  model: string;
  safety: 'auto' | 'disabled' | 'missing' | 'disabled_or_missing' | 'off';
  httpTopP: number | null;
  wsTopP: number | null;
}
export interface PassiveAccount {
  accountId: string; requestId: string; model: string; at: number; reason: string
  matched: boolean | null; inScope: boolean
  normalCount: number; abnormalCount: number
  signals: { websocket: boolean; safety: boolean | null; trustedHttp: boolean; topP: number | null; explicit: boolean; responseModel?: string; fasterModel?: string }
}
export type EncryptedReasoningMode = 'off' | 'cross_upstream' | 'always'
export interface PassiveStatus { accounts: PassiveAccount[]; dropped: number; scopePending?: boolean }
export interface Config {
  triggerPaused?: boolean;
  passive?: { enabled: boolean; plans: string[]; groups: string[]; rules: PassiveRule[] };
  requestModel: string; probeModel?: string; probeCases?: ProbeCase[]; timeline?: TimelineConfig;
  recovery?: RecoveryConfig; naming?: NamingConfig; weights?: WeightConfig; fastMode?: FastModeConfig; stripEncryptedReasoning?: EncryptedReasoningMode; quotaEstimate?: QuotaEstimateConfig; wecom?: WeComConfig; regionPresets?: string[]; siwcIntegration?: boolean;
  keyId: string; temperature: number | null; reasoningEffort: string; maxOutputTokens: number; timeoutSeconds: number;
  degradedModels: string[]; detectionMethod: DetectionMethod; detectionMethods?: DetectionMethod[]; confirmationMethod?: DetectionMethod | null; degradeRule: 'degraded_model' | 'target_mismatch'; normalGroupId: string; normalGroupIds?: string[]; aliases: Record<string, string>; lowConfidencePercent: number; degradedPercent: number; confirmationRounds: number;
  triggerErrorCodes: TriggerCode[]; triggerCooldownMinutes: number; triggerPlans: string[]; triggerGroups: string[]; pendingGroupId: string; moveBeforeDetection: boolean; autoRestore: boolean; restoreOriginal?: boolean; reviewTestGroup?: boolean;
  lowConfidenceRetries: number; failureRetries: number; requestRejectedAction: 'continue' | 'disable'; retryDelaySeconds: number; autoDisable: boolean; autoMoveGroup: boolean; onlyMoveFromNormalGroups?: boolean; targetGroupId: string; retentionDays: number; retentionPerAccount: number;
  schedules?: SchedulePlan[]; reviewScheduleActions?: boolean; skipDetectConfirm?: boolean; manualRestoreOriginal?: boolean;
  schedule: { enabled: boolean; kind: string; intervalMinutes: number; time: string; timezone: string; scope: string; accountIds: string[]; filter: Filter };
  autoCheckUpdates: boolean; updateIntervalHours: number; mirrorPrefix: string; maxConcurrency: number; probeJitterMaxMs?: number; challengesPerRound: number;
}
export type DetectionConfig = Pick<Config, 'requestModel' | 'probeModel' | 'detectionMethod' | 'detectionMethods' | 'confirmationMethod'>
export interface SchedulePlan {
  id: string; name: string; priority: number; schedule: Config['schedule']
}
export interface ScheduleState {
  nextDue: number | null; lastRunAt: number | null; error: string | null
  matched: number; submitted: number; busy: number; overlap: number
}
export type ScheduleStates = Record<string, ScheduleState>
export interface Group { id: string; name: string }
export interface TierConcurrency {
  tier: string
  label: string
  accounts: number
  schedulable: number
  usedSlots: number
  totalSlots: number
  availableSlots: number
}
export interface ModelConcurrency {
  model: string
  availableSlots: number
  usedSlots: number
  totalSlots: number
  schedulableAccounts: number
  cooledAccounts: number
}
export interface TodayModelUsage {
  model: string
  usd: number
  sharePct: number
  requests: number
  succeeded: number
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  cacheWriteTokens: number
  totalTokens: number
  cacheHitRate?: number | null
}
export interface TodayUsageBucket {
  available: boolean
  usd: number
  requests: number
  succeeded: number
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  cacheWriteTokens: number
  totalTokens: number
  cacheHitRate?: number | null
  models?: TodayModelUsage[]
}
export interface TodayUsageSummary extends TodayUsageBucket {
  hasTestKey?: boolean
  testKeyId?: string | null
  all?: TodayUsageBucket
  real?: TodayUsageBucket
  test?: TodayUsageBucket
  timezone: string
  updatedAt: number
}
export interface NormalConcurrencyResponse {
  scopeLabel: string
  normalGroupNames: string[]
  totalAccounts: number
  schedulableAccounts: number
  usedSlots: number
  totalSlots: number
  availableSlots: number
  byTier: TierConcurrency[]
  models: ModelConcurrency[]
  updatedAt: number
}
export interface OutboundProxy {
  id: string; name: string; endpoint: string; enabled: boolean
  country?: string | null; region?: string | null; city?: string | null; exitIp?: string | null
}
export interface Account {
  originalGroupIds?: string[]; id: string; name: string; email: string | null; provider: string; enabled: boolean; status: string; planType: string | null; groups: { id: string; name: string }[]; supported: boolean
  quota5hUsed?: number | null; quota5hResetAt?: string | null; quota5hKey?: string | null; quota5hLimitPercent?: number | null
  quota7dUsed?: number | null; quota7dResetAt?: string | null; quota7dKey?: string | null; quota7dLimitPercent?: number | null
  quotaSettingsSupported?: boolean
  quotaLimitReached?: boolean; usageCostUsd?: number | null
  capacityUsed?: number | null; capacityTotal?: number | null
  concurrencyLimit?: number | null; rpmLimit?: number | null
  activeSessions?: number | null; currentRpm?: number | null
  avgTps?: number | null; errorRate?: number | null
  statsRequests?: number | null; statsFailed?: number | null
  statsWindow?: '1h' | 'today' | null
  canRefreshToken?: boolean; accessTokenExpiresAt?: string | null
  notes?: string | null; weight?: number | null
  outboundProxyId?: string | null; outboundProxyName?: string | null; outboundProxyEndpoint?: string | null
  proxyCountry?: string | null; proxyRegion?: string | null; proxyCity?: string | null; proxyExitIp?: string | null
}
export interface Model { id: string; label: string; family: string }
export interface Bank { chunks?: number; rawBytes?: number; storedBytes?: number; hash: string; commit: string; builtAt: string; models: Model[]; calibrated?: boolean }
export interface Banks { capacityBytes?: number; active: Bank; previous: Bank | null; builtin: Bank; engineCommit: string; update: { checkedAt: number | null; lastAttemptAt: number | null; error: string | null; available: Bank | null; added: string[]; removed: string[] } }
export interface Progress { stage: string; stageStartedAt: number; updatedAt: number; detail: { nextAt?: number; receivedBytes?: number; outputBytes?: number; reasoningBytes?: number; requestId?: string; round?: number; attempt?: number; challenge?: number; challengeCount?: number; expectedCount?: number } }
export interface ProbeFailure { classification: string | null; code: string | null; retryAfterMs: number | null; httpStatus: number | null }
export interface Job { plan?: {id:string;name:string}; detectionMethod?: DetectionMethod; detectionMethods?: DetectionMethod[]; failure?: ProbeFailure | null; progress?: Progress; nextAt?: number; roundAttempts?: number; attemptLimit?: number; attemptCount: number; id: string; accountId: string; accountName: string; source: string; status: string; verdict: string; message: string; createdAt: number; finishedAt: number | null; roundCount: number; sampleCount: number; consecutive: number; prediction: string | null; probability: number | null; bankHash: string | null; disableState: string; groupState: string; triggerGroupVerified?: boolean; triggerCode?: TriggerCode | null }
export interface TriggerSource { code: TriggerCode; requestId: string | null; message: string | null; observedAt: number }
export interface ErrorTrigger { passive?: boolean; enabled: boolean; codes: TriggerCode[]; since: number | null; checkedAt: number | null; error: string | null; matchedAt: number | null; matchedAccount: string | null; matchedCode: TriggerCode | null; matchedTotal: number }
export interface MethodResult { method: DetectionMethod; verdict: string; confirmation: boolean; message: string }
export interface Report { originalGroupIds?: string[]; methodResults?: MethodResult[]; plan?: {id:string;name:string;autoRestore?:boolean}; trigger?: TriggerSource; source?: string; createdAt?: number; finishedAt?: number | null; roundAttempts?: number; progress?: Progress; id: string; accountId: string; accountName: string; status: string; verdict: string; message: string; config: Config; bankHash: string | null; bankCommit: string | null; engineCommit: string; disableState: string; disableError: string | null; groupState: string; triggerGroupVerified?: boolean; groupError: string | null; attempts: { requestId: string | null; at: number; error: string | null; diagnostics?: { audio?: AudioSignal; method?: DetectionMethod; topP?: number; kind: string; elapsedMs: number; receivedBytes: number; outputBytes?: number; reasoningBytes?: number; partial?: boolean; budgetMs: number | null; failure?: ProbeFailure } | null }[]; rounds: { audio?: AudioSignal; method?: DetectionMethod; topP?: number; probeResults?: ProbeCaseResult[]; confirmation?: boolean; number: number; verdict: string; finishedAt: number; score: null | { prediction: string; probability: number | null; decision?: string; rankingScore?: number | null; usedOutputs?: number; reason?: string; results: { model: string; label: string; family: string; probability: number | null; score?: number }[]; families: { family: string; display_name: string; probability: number }[] } }[] }
export type SiwcEligibility = 'unverified' | 'verified' | 'ineligible'
export interface SiwcSlotView {
  accountId: string
  bound: boolean
  enabled: boolean
  eligibility: SiwcEligibility
  eligibilityError?: string | null
  checkedAtMs?: number | null
  agentName: string
  clientIdPrefix: string
  subjectPrefix: string
  email?: string | null
  expiresAtMs: number
  earliestRefreshAtMs?: number | null
  lastRefreshAtMs?: number | null
  consecutiveRefreshFailures: number
  lastRefreshError?: string | null
  updatedAtMs: number
}
export interface SiwcStatus {
  detected: boolean
  enabledByConfig: boolean
  active: boolean
  pluginName?: string | null
  version?: string | null
  hasCustomEncryptionKey: boolean
  hasUpstreamBinding: boolean
  summary?: {
    totalOAuth: number
    bound: number
    enabled: number
    verified: number
    ineligible: number
    orphans: number
  } | null
  slots: Record<string, SiwcSlotView>
  error?: string | null
}
export interface SiwcBeginResult {
  sessionId: string
  authorizeUrl: string
  isReauth: boolean
  agentName: string
  expiresAtMs: number
}
export interface LogTokenDetails {
  inputTokens?: number | null
  outputTokens?: number | null
  cachedInputTokens?: number | null
  cacheWriteInputTokens?: number | null
  reasoningOutputTokens?: number | null
  totalTokens?: number | null
  inputTokensDisplay?: string
  outputTokensDisplay?: string
  cachedInputTokensDisplay?: string
  totalTokensDisplay?: string
}
export interface LogBillingView {
  longContextBillingApplied?: boolean
  inputAmountDisplay?: string
  outputAmountDisplay?: string
  cacheReadAmountDisplay?: string
  cacheWriteAmountDisplay?: string
  totalAmountDisplay?: string
  serviceTierDisplay?: string
  multiplierDisplay?: string
}
export interface LogLatencyDetails {
  admissionDecisionMs?: number | null
  accountSelectionWaitMs?: number | null
  capacityUsedSlots?: number | null
  capacityTotalSlots?: number | null
  transportDecisionWaitMs?: number | null
  wsConnectMs?: number | null
  upstreamHeadersMs?: number | null
  firstEventMs?: number | null
  firstReasoningMs?: number | null
  firstTextMs?: number | null
  openaiProcessingMs?: number | null
  upstreamResponseMs?: number | null
  upstreamApiOverheadMs?: number | null
  upstreamEngineMs?: number | null
  upstreamModelTtftMs?: number | null
  upstreamModelGenerationMs?: number | null
}
export interface RequestLogItem {
  id: string
  createdAt: string
  createdAtDisplay?: string
  logicalOutcome: string
  recovered: boolean
  errorOrigin: string
  clientStatusCode?: number | null
  upstreamStatusCode?: number | null
  errorCode?: string | null
  errorMessage?: string | null
  upstreamErrorMessage?: string | null
  retryAfterMs?: number | null
  errorKind?: string | null
  websocketCloseCode?: number | null
  continuationUnavailableReason?: string | null
  upstreamConnectionExitReason?: string | null
  clientApiKeyName?: string | null
  clientIp?: string | null
  userAgent?: string | null
  clientTransport?: string | null
  route?: string | null
  model?: string | null
  requestedModel?: string | null
  upstreamModel?: string | null
  serviceTier?: string | null
  reasoningEffort?: string | null
  subagentKind?: string | null
  compact?: boolean
  provider?: string | null
  authenticationKind?: string | null
  accountId?: string | null
  accountEmail?: string | null
  accountName?: string | null
  accountPlanType?: string | null
  accountPlanTypeDisplay?: string | null
  upstreamTransport?: string | null
  tokenDetails?: LogTokenDetails | null
  billing?: LogBillingView | null
  latencyDetails?: LogLatencyDetails | null
  firstTokenLatencyMs?: number | null
  latencyMs?: number | null
}
export interface RequestLogPage {
  items: RequestLogItem[]
  currentPage: number
  pageSize: number
  total: number
  probeKeyName?: string | null
  hiddenProbeCount?: number
  totalApproximate?: boolean
}
export interface RequestLogAttempt {
  id: string
  attemptIndex: number
  trigger?: string
  provider?: string
  model?: string | null
  transport?: string
  sendState?: string
  outcome: string
  downstreamCommitted?: boolean | null
  statusCode?: number | null
  providerErrorCode?: string | null
  failureClass?: string | null
  inputTokens?: number | null
  outputTokens?: number | null
  cachedInputTokens?: number | null
  totalTokens?: number | null
  firstTokenMs?: number | null
  latencyMs?: number | null
  accountId?: string | null
  accountName?: string | null
  accountEmail?: string | null
  authenticationKind?: string | null
  startedAt?: string
  completedAt?: string | null
}
export interface RequestLogDetail {
  id: string
  requestId?: string
  createdAt?: string
  createdAtDisplay?: string
  logicalOutcome: string
  recovered?: boolean
  errorOrigin?: string
  errorCode?: string | null
  errorKind?: string | null
  message?: string | null
  retryAfterMs?: number | null
  websocketCloseCode?: number | null
  continuationUnavailableReason?: string | null
  upstreamConnectionExitReason?: string | null
  clientApiKeyId?: string | null
  routingScope?: string
  routingGroupNamesSnapshot?: string[]
  provider?: string | null
  authenticationKind?: string | null
  accountId?: string | null
  accountEmail?: string | null
  accountName?: string | null
  route?: string
  model?: string | null
  requestedModel?: string | null
  upstreamModel?: string | null
  serviceTier?: string | null
  protocol?: string
  httpVersion?: string | null
  clientTransport?: string
  upstreamTransport?: string | null
  clientStatusCode?: number | null
  upstreamStatusCode?: number | null
  statusCode?: number | null
  websocketPool?: { kind: string } | null
  attemptCount?: number
  responseId?: string | null
  upstreamRequestId?: string | null
  clientIp?: string | null
  userAgent?: string | null
  reasoningEffort?: string | null
  subagentKind?: string | null
  compact?: boolean | null
  firstTokenLatencyMs?: number | null
  latencyMs?: number | null
  latencyMsDisplay?: string
  latencyDetails?: LogLatencyDetails | null
  tokenDetails?: LogTokenDetails | null
  billing?: LogBillingView | null
  costs?: { currency: string; estimatedAmount: string }[]
  upstreamError?: {
    code?: string | null
    errorType?: string | null
    message?: string | null
    param?: string | null
    closeReason?: string | null
    lastEventType?: string | null
  } | null
  attempts?: RequestLogAttempt[]
  attemptsComplete?: boolean
  opsErrors?: UpstreamErrorItem[]
  metadata?: Record<string, unknown> | null
}
export interface UpstreamErrorItem {
  id: string
  requestId?: string | null
  clientApiKeyName?: string | null
  kind?: string
  operation?: string
  protocol?: string | null
  clientTransport?: string | null
  provider?: string | null
  authenticationKind?: string | null
  accountId?: string | null
  accountName?: string | null
  accountEmail?: string | null
  accountPlanType?: string | null
  accountPlanTypeDisplay?: string | null
  route?: string
  model?: string | null
  requestedModel?: string | null
  upstreamModel?: string | null
  clientStatusCode?: number | null
  upstreamStatusCode?: number | null
  transport?: string | null
  attemptIndex?: number | null
  failureClass?: string
  upstreamSendState?: string | null
  providerErrorCode?: string | null
  upstreamRequestId?: string | null
  latencyMs?: number | null
  clientIp?: string | null
  userAgent?: string | null
  reasoningEffort?: string | null
  message?: string
  errorDetails?: string | null
  metadata?: {
    source?: string
    component?: string
    upstreamConnectionExitReason?: string | null
    continuationUnavailableReason?: string | null
  } | null
  createdAt?: string
  createdAtDisplay?: string
}
export interface UpstreamErrorPage {
  items: UpstreamErrorItem[]
  currentPage: number
  pageSize: number
  total: number
  probeKeyName?: string | null
  hiddenProbeCount?: number
  totalApproximate?: boolean
}
export interface PromptTestUsage {
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  reasoningTokens: number
}
export interface PromptTestResult {
  accountId: string
  ok: boolean
  status?: number | null
  elapsedMs: number
  requestId?: string | null
  upstreamModel?: string | null
  text: string
  reasoning?: string | null
  partial: boolean
  usage?: PromptTestUsage | null
  error?: string | null
  rawError?: string | null
}
export interface PromptTestResponse {
  model: string
  reasoningEffort: string
  results: PromptTestResult[]
}
export interface FastPricingStatus {
  totalFastModels: number
  fast1xModels: number
  totalUltrafastModels: number
  ultrafast1xModels: number
  fastOverriddenModels: number
  sampleModels: string[]
}
export interface FastPricingResponse {
  ok: boolean
  action: 'status' | 'apply_1x' | 'restore'
  updated: number
  reset: number
  status: FastPricingStatus
}
export interface Bridge { version: number; theme: string; request(input: { method: string; path: string; query?: string; contentType?: string; body?: string }): Promise<{ status: number; contentType: string; body: ArrayBuffer }> }
declare global { interface Window { codexProxyPlugin?: Bridge } }
