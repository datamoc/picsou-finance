import { Suspense, useState, useMemo } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import {
  useAccounts,
  useAccountTree,
  useRealEstateSummary,
  useSetDisplayOrder,
  useSetListCollapsed,
} from '@/features/accounts/hooks'
import { orderAccountsForList, splitCollapsed } from '@/features/accounts/display'
import { useHistory } from '@/features/history/hooks'
import type { NetWorthPoint } from '@/features/history/api'
import { useSavingsSuggestions } from '@/features/savings/hooks'
import { usePeerLoansOverview } from '@/features/peer-loans/hooks'
import { AddPropertyModal } from '@/components/property/AddPropertyModal'
import { lazyWithRetry } from '@/lib/chunk-reload'
import { ExportAccountsModal } from '@/components/shared/ExportAccountsModal'
import { AddScpiModal } from '@/components/scpi/AddScpiModal'
import { EmptyState } from '@/components/shared/EmptyState'
import { ErrorState } from '@/components/shared/ErrorState'
import { PageHeader } from '@/components/shared/PageHeader'
import { Button } from '@astryxdesign/core/Button'
import { Card } from '@astryxdesign/core/Card'
import { Icon } from '@astryxdesign/core/Icon'
import { MoreMenu } from '@astryxdesign/core/MoreMenu'
import { SegmentedControl, SegmentedControlItem } from '@astryxdesign/core/SegmentedControl'
import { Skeleton } from '@astryxdesign/core/Skeleton'
import { Tab, TabList } from '@astryxdesign/core/TabList'
import { Text } from '@astryxdesign/core/Text'
import type { DropdownMenuOption } from '@astryxdesign/core/DropdownMenu'
import { ArrowsDownUp, Check, DownloadSimple, Eye, EyeSlash, HandCoins, PiggyBank, PlugsConnected, Plus, Wallet } from '@phosphor-icons/react'
import { useMoney } from '@/hooks/use-money'
import { HOLDING_ACCOUNT_TYPES } from '@/lib/constants'
import { ASSET_GROUP_ORDER, accountTypesOf, type AssetGroup } from '@/features/accounts/asset-groups'
import { accountInvestedAt, accountPnlAt, hasMeasurableGain } from '@/features/accounts/pnl'
import { useAppStore } from '@/stores/app-store'
import type { AccountType } from '@/types/api'
import { groupAccountEntries, moveInGroup, netWorthContribution, type AccountEntry } from './account-list'
import { AccountGroupList } from './AccountGroupList'
import { PositionsCard } from './PositionsCard'
import { AccountsSummaryCard } from './AccountsSummaryCard'
import { gainFact, realEstateFacts, receivableFacts, type RealEstateView } from './summary-facts'

type AssetFilter = 'ALL' | AssetGroup

// In the list's order, so the first filters are the first groups below them.
const FILTER_KEYS: AssetFilter[] = ['ALL', ...ASSET_GROUP_ORDER]
const CATEGORY_FILTER_KEYS: AssetFilter[] = FILTER_KEYS.filter((f) => f !== 'ALL')

// Derived from the shared groups, so a filter and the home page's allocation never disagree on
// where an account type belongs.
const ASSET_FILTER_MAP: Record<AssetFilter, AccountType[] | null> = {
  ALL: null,
  ...(Object.fromEntries(CATEGORY_FILTER_KEYS.map((f) => [f, accountTypesOf(f as AssetGroup)])) as Record<AssetGroup, AccountType[]>),
}

// The tab panel the type tabs control: the summary and the list below them.
const PANEL_ID = 'accounts-panel'

const AddAccountModal = lazyWithRetry(() =>
  import('@/components/shared/AddAccountModal').then((m) => ({ default: m.AddAccountModal })),
)

// ─── Main page ────────────────────────────────────────────────────────────────

export function AccountsPage() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const money = useMoney()

  const { data: accounts, isLoading: isAccountsLoading, isError: isAccountsError, refetch: refetchAccounts } = useAccounts()
  // The demo adapter has no handler for the export route, and an unhandled route resolves to
  // {} -- which here would download a corrupt workbook instead of failing visibly.
  const demoMode = useAppStore(state => state.demoMode)
  const { data: savingsSuggestions } = useSavingsSuggestions()
  const hasSavingsSuggestions = Array.isArray(savingsSuggestions) && savingsSuggestions.length > 0

  const [showCreateModal, setShowCreateModal] = useState(false)
  const [createModalMounted, setCreateModalMounted] = useState(false)
  const [createType, setCreateType] = useState<AccountType | undefined>()
  const [showPropertyModal, setShowPropertyModal] = useState(false)
  const [showExportModal, setShowExportModal] = useState(false)
  const [showScpiModal, setShowScpiModal] = useState(false)
  const [selectedFilter, setFilter] = useState<AssetFilter>('ALL')
  // The co-holders the accounts name: the list, the totals and the tabs follow the pick.
  // Component-local on purpose (ADR 2026-04-05): a remembered filter would hide accounts.
  const [holderId, setHolderId] = useState<number | null>(null)
  // A type is offered once the member has an account of it, in the list's order. An empty type
  // had its own tab behind a "More" menu; everything it led to (a property, a loan to a relative)
  // is in "Add an account".
  const { nonPocketAccounts: allNonPocketAccounts } = useAccountTree(accounts)
  const tabs = useMemo<AssetFilter[]>(
    () => [
      'ALL',
      ...CATEGORY_FILTER_KEYS.filter((f) => {
        const types = ASSET_FILTER_MAP[f]
        return types != null && allNonPocketAccounts.some((a) => types.includes(a.type))
      }),
    ],
    [allNonPocketAccounts],
  )
  // A tab that empties (its last account deleted) hands over to "All" rather than an empty page.
  const filter: AssetFilter = tabs.includes(selectedFilter) ? selectedFilter : 'ALL'
  const [reorderMode, setReorderMode] = useState(false)
  // A filtered list must not be saved as the whole order.
  const reorderActive = reorderMode && filter === 'ALL' && holderId === null
  const setDisplayOrder = useSetDisplayOrder()
  const setListCollapsed = useSetListCollapsed()
  const [showClosed, setShowClosed] = useState(false)
  const [realEstateView, setRealEstateView] = useState<RealEstateView>('gross')

  // A closed peer loan is a 0 EUR receivable. It stays reachable under the Receivables
  // filter, but it is not an "active" account on the default list.
  const peerLoansOverview = usePeerLoansOverview()
  // Closed loans are filtered out with the overview response, so wait for it before
  // painting the list: otherwise a closed (0 EUR) loan flashes for a frame before vanishing.
  const isLoading = isAccountsLoading || peerLoansOverview.isLoading
  const closedPeerLoanIds = useMemo(
    () => new Set((peerLoansOverview.data?.loans ?? [])
      .filter((loan) => loan.closedAt)
      .map((loan) => loan.accountId)),
    [peerLoansOverview.data],
  )
  // Each loan's state and progress, read by its row in the list.
  const peerLoansById = useMemo(
    () => new Map((peerLoansOverview.data?.loans ?? []).map((loan) => [loan.accountId, loan])),
    [peerLoansOverview.data],
  )
  // The co-holders the accounts name, once each and in a stable order: the filter below picks
  // one of them. One holder only, and there is nothing to filter by.
  const holders = useMemo(() => {
    const byId = new Map((accounts ?? []).flatMap((a) => a.holders ?? []).map((h) => [h.memberId, h]))
    return [...byId.values()].sort((a, b) => a.memberId - b.memberId)
  }, [accounts])
  const showHolders = holders.length > 1
  const heldAccounts = useMemo(
    () => holderId === null || !showHolders
      ? accounts
      : accounts?.filter((a) => a.holders?.some((h) => h.memberId === holderId)),
    [accounts, holderId, showHolders],
  )
  const visibleAccounts = useMemo(() => {
    if (!heldAccounts) return heldAccounts
    const hideClosed = closedPeerLoanIds.size > 0
      && (filter === 'ALL' || (filter === 'RECEIVABLES' && !showClosed))
    return hideClosed ? heldAccounts.filter((account) => !closedPeerLoanIds.has(account.id)) : heldAccounts
  }, [heldAccounts, filter, showClosed, closedPeerLoanIds])

  // Every loan closed and hidden: the tab says so and offers them back, rather than "no account".
  const onlyClosedLoans = filter === 'RECEIVABLES' && !showClosed && closedPeerLoanIds.size > 0

  // ── Pocket grouping ──────────────────────────────────────────────────────────
  //
  // Pockets (accounts with parentAccountId set) are excluded from the flat list
  // to avoid double-counting their balance. They are listed under their parent
  // wallet instead. See useAccountTree for the orphaned-pocket
  // fallback (parent wallet soft-deleted) that keeps such a pocket from vanishing.

  const { nonPocketAccounts, walletGroups: allWalletGroups } = useAccountTree(visibleAccounts)

  // All non-pocket IDs for history query (split mode for per-account breakdown; full history so ALL reaches past 12 months)
  const allAccountIds = useMemo(() => nonPocketAccounts.map((a) => a.id), [nonPocketAccounts])
  const { data: historyData, isLoading: isHistoryLoading } = useHistory(allAccountIds, 1200, true)

  // Non-pocket accounts filtered by type
  const filteredNonPockets = useMemo(() => {
    const types = ASSET_FILTER_MAP[filter]
    if (!types) return nonPocketAccounts
    return nonPocketAccounts.filter((a) => types.includes(a.type))
  }, [nonPocketAccounts, filter])

  // A wallet's pockets, shown under it whatever the filter: the filter picks the wallet by its own type.
  const pocketsOf = useMemo(
    () => new Map(allWalletGroups.map(({ wallet, pockets }) => [wallet.id, pockets])),
    [allWalletGroups],
  )
  // The manual order applies to the "All" list only; a category keeps the natural order. Wallets
  // and plain accounts share one order now that both sit in their family's group.
  const orderedEntries = useMemo<AccountEntry[]>(() => {
    const ordered = filter === 'ALL' ? orderAccountsForList(filteredNonPockets) : filteredNonPockets
    return ordered.map((account) => ({ account, pockets: pocketsOf.get(account.id) ?? [] }))
  }, [filteredNonPockets, filter, pocketsOf])
  // Collapsed accounts hide behind the recap under "All", and stay counted in every total and
  // chart. Arranging shows them all, to expand one again.
  const { shown: shownEntries, collapsed: collapsedEntries } = useMemo(
    () =>
      filter === 'ALL'
        ? splitCollapsed(orderedEntries, (e) => e.account)
        : { shown: orderedEntries, collapsed: [] as AccountEntry[] },
    [orderedEntries, filter],
  )
  const listGroups = useMemo(
    () => groupAccountEntries(reorderActive ? orderedEntries : shownEntries),
    [reorderActive, orderedEntries, shownEntries],
  )
  // The positions of the tab's accounts and of their pockets, collapsed ones included: like every
  // total and chart, the card counts what the list folds away.
  const positionAccountIds = useMemo(
    () => new Set(filteredNonPockets.flatMap((a) => [a.id, ...(pocketsOf.get(a.id) ?? []).map((p) => p.id)])),
    [filteredNonPockets, pocketsOf],
  )
  const collapsedCount = collapsedEntries.length
  const collapsedTotal = collapsedEntries.reduce((sum, { account }) => sum + netWorthContribution(account), 0)

  // Display prefs are per (member, account): every viewer arranges their own view,
  // owned or shared — nothing leaks from one viewer to another.
  const moveAccount = (accountId: number, step: -1 | 1) => {
    const ids = moveInGroup(listGroups, accountId, step)
    if (ids) setDisplayOrder.mutate(ids)
  }

  // Whether the current filter has a gain/loss worth showing: an investment account, whose
  // basis comes from its holdings, or a property, whose basis is its purchase price plus fees.
  // Cash-only filters are excluded on purpose -- their PnL is always 0.
  const hasPnl = filteredNonPockets.some(
    a => HOLDING_ACCOUNT_TYPES.includes(a.type) || hasMeasurableGain(a)
  )

  // Summary card values (pockets excluded — their balance is already in the wallet). The
  // member's share only, like the gain beside it, which comes from the server-weighted history.
  const totalBalance = filteredNonPockets.reduce((sum, a) => sum + netWorthContribution(a), 0)

  // PnL from the latest history point for filtered non-pocket accounts
  const { pnl, pnlPct, totalInvested } = useMemo(() => {
    if (!historyData || !Array.isArray(historyData) || historyData.length === 0 || filteredNonPockets.length === 0) {
      return { pnl: null, pnlPct: null, totalInvested: null }
    }
    const latest = historyData[historyData.length - 1]
    if (!latest || !latest.accounts) return { pnl: null, pnlPct: null, totalInvested: null }

    let inv = 0
    let pnlSum = 0
    let hasObservation = false
    let hasUnknownBasis = false
    for (const a of filteredNonPockets) {
      const ap = latest.accounts[String(a.id)]
      if (ap) {
        hasObservation = true
        const accountInvested = accountInvestedAt(a, ap)
        const accountPnl = accountPnlAt(a, ap)
        if (accountInvested == null || accountPnl == null) {
          hasUnknownBasis = true
          continue
        }
        inv += accountInvested
        pnlSum += accountPnl
      }
    }
    if (!hasObservation || hasUnknownBasis) {
      return { pnl: null, pnlPct: null, totalInvested: null }
    }
    const pct = inv > 0 ? (pnlSum / inv) * 100 : null
    return { pnl: pnlSum, pnlPct: pct, totalInvested: inv }
  }, [historyData, filteredNonPockets])

  // Under Real estate the server's position gives the gain against each purchase price, with the
  // debt and equity the history cannot give; the other types measure theirs from the history.
  // Asked for as soon as the member holds a property, not when the tab opens: arriving after the
  // card, the figures pushed the list down on every first visit.
  const realEstate = useRealEstateSummary(tabs.includes('REAL_ESTATE'))
  const hasRealEstateDebt = realEstate.data != null
    && (realEstate.data.outstandingDebt + realEstate.data.paperDebt) > 0
  const showNetRealEstate = filter === 'REAL_ESTATE' && hasRealEstateDebt && realEstateView === 'net'
  const realEstateLoanIds = useMemo(() => {
    if (!realEstate.data) return []
    const ids = new Set<number>()
    for (const line of realEstate.data.properties) {
      for (const loan of line.loans ?? []) ids.add(loan.accountId)
    }
    for (const line of realEstate.data.paper) {
      for (const loan of line.loans ?? []) ids.add(loan.accountId)
    }
    return [...ids].map(String)
  }, [realEstate.data])

  // The selection's amount at each reading, from the per-account history the page already holds:
  // each account's point is its share of net worth (a loan counts against it), as in the total.
  // Under Debts both read as what is owed; under Real estate's net view linked mortgages subtract
  // from the property value.
  const isDebtFilter = filter === 'DEBTS'
  const summaryHistory = useMemo<NetWorthPoint[] | null>(() => {
    if (!historyData) return isHistoryLoading ? null : []
    const ids = showNetRealEstate
      ? [...filteredNonPockets.map((a) => String(a.id)), ...realEstateLoanIds]
      : filteredNonPockets.map((a) => String(a.id))
    return historyData
      .filter((point) => point.accounts)
      .map((point) => {
        const total = ids.reduce((sum, id) => sum + (point.accounts![id]?.total ?? 0), 0)
        return { ...point, total: isDebtFilter ? -total : total }
      })
  }, [historyData, isHistoryLoading, filteredNonPockets, isDebtFilter, showNetRealEstate, realEstateLoanIds])
  const isReceivables = filter === 'RECEIVABLES'
  const summaryLabel =
    filter === 'ALL'
      ? t('dashboard.netWorth')
      : isDebtFilter
        ? t('accounts.stillOwed')
        : isReceivables
          ? t('accounts.owedToYou')
          : showNetRealEstate
            ? t('property.summary.net')
            : t('accounts.total')
  const summaryValue = isDebtFilter
    ? -totalBalance
    : showNetRealEstate && realEstate.data
      ? realEstate.data.netValue + realEstate.data.paperNet
      : totalBalance
  const { facts: summaryFacts, footnote: summaryFootnote } = useMemo(() => {
    if (filter === 'REAL_ESTATE') {
      return realEstate.data
        ? realEstateFacts(realEstate.data, t, money, showNetRealEstate ? 'net' : 'gross')
        : { facts: [] }
    }
    if (isReceivables) return { facts: peerLoansOverview.data ? receivableFacts(peerLoansOverview.data, t, money) : [] }
    const hasGain = hasPnl && pnl !== null && totalInvested !== null && totalInvested > 0
    return { facts: hasGain ? [gainFact({ amount: pnl, percent: pnlPct }, t, money)] : [] }
  }, [filter, isReceivables, realEstate.data, showNetRealEstate, peerLoansOverview.data, hasPnl, pnl, pnlPct, totalInvested, t, money])
  const realEstateViewToggle = filter === 'REAL_ESTATE' && hasRealEstateDebt ? (
    <div className="w-full @[34rem]:w-auto">
      <SegmentedControl
        label={t('property.summary.view')}
        value={realEstateView}
        onChange={(v) => setRealEstateView(v as RealEstateView)}
        size="sm"
        layout="fill"
      >
        <SegmentedControlItem value="gross" label={t('property.summary.views.gross')} />
        <SegmentedControlItem value="net" label={t('property.summary.views.net')} />
      </SegmentedControl>
    </div>
  ) : undefined
  // Read once per visit: the period's first day must not move under the member's eyes.
  const [now] = useState(() => new Date())

  // With the Immobilier filter on, "add an account" almost certainly means "add a property",
  // so the primary action goes straight to the guided flow instead of the generic picker.
  const addingProperty = filter === 'REAL_ESTATE'

  function handleOpenCreate(type?: AccountType) {
    if (!type && addingProperty) {
      setShowPropertyModal(true)
      return
    }
    setCreateType(type)
    setCreateModalMounted(true)
    setShowCreateModal(true)
  }

  const hasAnyAccounts = (accounts?.length ?? 0) > 0

  const showsTabs = hasAnyAccounts && !reorderActive && tabs.length > 1
  const addLabel = filter === 'RECEIVABLES'
    ? t('peerLoan.create')
    : addingProperty ? t('property.add.action') : t('accounts.addAccount')
  // One main action, and the rest behind "More": four buttons wrapped onto two lines on a phone.
  const moreActions: DropdownMenuOption[] = [
    ...(filter === 'ALL' && holderId === null
      ? [{ label: t('accounts.reorder'), icon: <Icon icon={ArrowsDownUp} />, onClick: () => setReorderMode(true) }]
      : []),
    ...(addingProperty
      ? [{ label: t('scpi.add.action'), icon: <Icon icon={Plus} />, onClick: () => setShowScpiModal(true) }]
      : []),
    ...(filter === 'RECEIVABLES' && closedPeerLoanIds.size > 0
      ? [{
          label: t(showClosed ? 'accounts.hideClosedLoans' : 'accounts.showClosedLoans'),
          icon: <Icon icon={showClosed ? EyeSlash : Eye} />,
          onClick: () => setShowClosed((value) => !value),
        }]
      : []),
    // The connections are part of Accounts: they feed it, and a stale row sends the member there.
    { label: t('sync.connections'), icon: <Icon icon={PlugsConnected} />, href: '/sync' },
    // The demo has no export route: an unhandled one resolves to {}, a corrupt workbook.
    ...(!demoMode && hasAnyAccounts
      ? [{ label: t('accounts.export.button'), icon: <Icon icon={DownloadSimple} />, onClick: () => setShowExportModal(true) }]
      : []),
  ]

  return (
    <div className="space-y-6">
      <PageHeader
        title={t('accounts.title')}
        actions={
          reorderActive ? (
            <Button label={t('accounts.doneReordering')} variant="primary" icon={<Icon icon={Check} />} onClick={() => setReorderMode(false)} />
          ) : (
            <div className="flex items-center gap-2">
              <Button
                label={addLabel}
                variant="primary"
                icon={<Icon icon={Plus} />}
                onClick={() => (filter === 'RECEIVABLES' ? handleOpenCreate('PEER_LOAN') : handleOpenCreate())}
              />
              <MoreMenu label={t('accounts.moreActions')} variant="secondary" items={moreActions} alignment="end" presentation="adaptive" />
            </div>
          )
        }
      />

      {hasSavingsSuggestions && (
        <Card padding={4}>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
            <span aria-hidden className="flex size-9 shrink-0 items-center justify-center rounded-full bg-muted text-muted-foreground">
              <PiggyBank className="size-5" />
            </span>
            <Text weight="medium">{t('savings.suggestionsBanner', { count: savingsSuggestions!.length })}</Text>
            <span className="ms-auto">
              <Button
                label={t('savings.configureSavings')}
                variant="secondary"
                size="sm"
                onClick={() => navigate(`/accounts/${savingsSuggestions![0].accountId}?tab=config`)}
              />
            </span>
          </div>
        </Card>
      )}

      {/* The account types as tabs over one panel: a few for most members, scrolled sideways
          when there are more than the row holds. Hidden while arranging, which covers "All", and
          kept with a single type: its tab is where that type's own cards and actions are. */}
      {showsTabs && (
        // `outsetStart` puts the first label on the title's line, its hover paint in the gutter. It
        // reads the gutter from an Astryx container; the page's is a plain div, so it is given
        // here. Its smallest value (1rem, on a phone) is enough: the move stops at a tab's 12px.
        <TabList
          value={filter}
          onChange={(v) => setFilter(v as AssetFilter)}
          role="tablist"
          edge="outsetStart"
          hasDivider
          className="[--container-padding-inline-start:1rem]"
        >
          {tabs.map((f) => (
            <Tab key={f} value={f} label={t(`accounts.filters.${f}`)} panelId={PANEL_ID} />
          ))}
        </TabList>
      )}

      {/* One button per co-holder once several people share the accounts: the list, the totals
          and the summary below all follow the pick, like the type tabs above them. */}
      {showHolders && (
        <div role="group" aria-label={t('accounts.holders.title')} className="flex flex-wrap items-center gap-2">
          {[{ memberId: null, displayName: t('accounts.holders.all') }, ...holders].map((holder) => (
            <Button
              key={holder.memberId ?? 'all'}
              label={holder.displayName}
              variant={holderId === holder.memberId ? 'primary' : 'secondary'}
              size="sm"
              aria-pressed={holderId === holder.memberId}
              onClick={() => setHolderId(holder.memberId)}
            />
          ))}
        </div>
      )}

      {/* A tab panel only under tabs: without them it is a plain block, not a panel of nothing. */}
      <div
        className="space-y-6"
        {...(showsTabs ? { id: PANEL_ID, role: 'tabpanel', 'aria-label': t(`accounts.filters.${filter}`) } : {})}
      >
        {/* One card per tab, Receivables and Real estate included: their own figures (what a
            property still owes, the interest a relative owes) sit under its curve. */}
        {hasAnyAccounts && !isLoading && filteredNonPockets.length > 0 && (
          <AccountsSummaryCard
            // A new type starts on its own figures, not on the period picked for the last one.
            key={filter}
            label={summaryLabel}
            value={summaryValue}
            history={summaryHistory}
            neutralChange={isDebtFilter || isReceivables}
            facts={summaryFacts}
            footnote={summaryFootnote}
            now={now}
            headerControl={realEstateViewToggle}
            variation={{ accounts: filteredNonPockets, history: historyData ?? null }}
          />
        )}

        {isAccountsError ? (
          <ErrorState title={t('common.error')} onRetry={() => void refetchAccounts()} />
        ) : isLoading ? (
          <Card padding={5}>
            <div className="space-y-4" aria-hidden>
              {Array.from({ length: 4 }).map((_, i) => (
                <Skeleton key={i} height={40} />
              ))}
            </div>
          </Card>
        ) : filteredNonPockets.length === 0 ? (
          <Card padding={5}>
            {onlyClosedLoans ? (
              <EmptyState
                className="py-8"
                icon={<HandCoins className="size-10" />}
                title={t('accounts.allLoansClosed')}
                action={{ label: t('accounts.showClosedLoans'), onClick: () => setShowClosed(true) }}
              />
            ) : (
              <EmptyState
                className="py-8"
                icon={<Wallet className="size-10" />}
                title={t('accounts.noAccounts')}
              />
            )}
          </Card>
        ) : (
          <div className="space-y-4">
            <AccountGroupList
              groups={listGroups}
              showHeadings={filter === 'ALL'}
              showHolders={showHolders}
              peerLoans={peerLoansById}
              arrange={reorderActive ? {
                onMove: moveAccount,
                onToggleCollapsed: (account) => setListCollapsed.mutate({ id: account.id, collapsed: !account.listCollapsed }),
                isPending: setDisplayOrder.isPending || setListCollapsed.isPending,
              } : undefined}
            />

            {/* Collapsed recap: hidden accounts stay counted in every total and chart */}
            {filter === 'ALL' && !reorderActive && collapsedCount > 0 && (
              <Card padding={4}>
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                  <EyeSlash className="size-4 text-muted-foreground" aria-hidden />
                  <Text weight="medium">{t('accounts.collapsedRecap', { count: collapsedCount })}</Text>
                  <Text weight="medium" hasTabularNumbers>{money.amount(collapsedTotal)}</Text>
                  <Text color="secondary">{t('accounts.collapsedHint')}</Text>
                  <span className="ms-auto">
                    <Button label={t('accounts.manageCollapsed')} variant="secondary" size="sm" onClick={() => setReorderMode(true)} />
                  </span>
                </div>
              </Card>
            )}
          </div>
        )}

        {/* What the tab's accounts hold, line by line. It renders nothing on a tab whose accounts
            hold no position (current accounts, property). */}
        {!isAccountsError && !isLoading && <PositionsCard accountIds={positionAccountIds} />}
      </div>

      {showPropertyModal && (
        <AddPropertyModal open onOpenChange={setShowPropertyModal} />
      )}

      <ExportAccountsModal
        open={showExportModal}
        onOpenChange={setShowExportModal}
        accounts={accounts ?? []}
      />
      {showScpiModal && (
        <AddScpiModal open onOpenChange={setShowScpiModal} />
      )}


      {createModalMounted && (
        <Suspense fallback={null}>
          <AddAccountModal
            open={showCreateModal}
            onOpenChange={setShowCreateModal}
            defaultType={createType}
            onCreated={(created) => {
              if (created.type === 'PEER_LOAN') {
                navigate(`/accounts/${created.id}`)
              }
            }}
          />
        </Suspense>
      )}
    </div>
  )
}
