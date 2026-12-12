import { useTranslation } from 'react-i18next'
import { useLocation, useNavigate } from 'react-router'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Progress } from '@/components/ui/progress'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { useAccounts, useUpdateDebtMetadata } from '@/features/accounts/hooks'
import { buildBackState } from '@/lib/back-navigation'
import { formatApiError } from '@/lib/errors'
import { formatPercent, localeFromLanguage, capitalizeFirst, toDate } from '@/lib/utils'
import type { Account, DebtInfo, LinkedLoan, RealEstatePropertyLine } from '@/types/api'

interface PropertyFinancingCardProps {
  line: RealEstatePropertyLine
  /** Loans are written through their own account, so only the property's owner gets the controls. */
  canEdit: boolean
}

/**
 * A loan carries more than the link: `PUT /accounts/{id}/debt` upserts the whole row, so an
 * association must resend every field or it would wipe the rate, dates and lender.
 */
function debtRequest(debt: DebtInfo, linkedAccountId: number | null) {
  return {
    linkedAccountId,
    borrowedAmount: debt.borrowedAmount,
    interestRate: debt.interestRate ?? undefined,
    monthlyPayment: debt.monthlyPayment ?? undefined,
    lenderName: debt.lenderName ?? undefined,
    startDate: debt.startDate ?? undefined,
    endDate: debt.endDate ?? undefined,
    insuranceMonthly: debt.insuranceMonthly ?? undefined,
    fileFees: debt.fileFees ?? undefined,
  }
}

/**
 * The mortgages attached to a property, and the equity left once they are paid.
 *
 * <p>Each loan is weighted by the member's share of <em>that loan</em>, which need not match
 * their share of the property — one partner can own more of the house while the mortgage is
 * split evenly.
 *
 * <p>The owner can also attach a loan from here: a credit already linked elsewhere, or one
 * without its borrowed amount yet, is not offered — the debt endpoint requires the full row.
 */
export function PropertyFinancingCard({ line, canEdit }: PropertyFinancingCardProps) {
  const { t, i18n } = useTranslation()
  const navigate = useNavigate()
  const location = useLocation()
  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const { data: accounts } = useAccounts()
  const updateDebt = useUpdateDebtMetadata()

  const loans = (accounts ?? []).filter(account => account.type === 'LOAN')
  const loansById = new Map(loans.map(loan => [loan.id, loan]))
  const attachable = canEdit
    ? loans.filter(loan =>
        loan.isOwner !== false
        && loan.debt != null
        && loan.debt.linkedAccountId == null,
      )
    : []

  const ltv = line.grossValue > 0 ? (line.outstandingDebt / line.grossValue) * 100 : 0
  const equityPct = Math.max(0, Math.min(100, 100 - ltv))

  // Nothing to finance and nothing to attach: an empty card would just be noise.
  if (line.loans.length === 0 && attachable.length === 0) return null

  function attach(loan: Account) {
    if (!loan.debt) return
    updateDebt.mutate({ id: loan.id, data: debtRequest(loan.debt, line.accountId) })
  }

  function detach(loan: LinkedLoan) {
    const account = loansById.get(loan.accountId)
    if (!account?.debt) return
    updateDebt.mutate({ id: loan.accountId, data: debtRequest(account.debt, null) })
  }

  return (
    <Card>
      <CardHeader className="pb-3">
        <CardTitle className="text-base">{t('property.financing.title')}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <Stat label={t('property.financing.gross')} value={<CurrencyDisplay value={line.grossValue} />} />
          <Stat label={t('property.financing.debt')} value={<CurrencyDisplay value={line.outstandingDebt} />} />
          <Stat
            label={t('property.financing.net')}
            value={<CurrencyDisplay value={line.netValue} />}
            className={line.netValue < 0 ? 'text-destructive' : ''}
          />
        </div>

        <div className="space-y-2">
          <Progress value={equityPct} />
          <p className="text-xs text-muted-foreground">
            {t('property.financing.equityShare', { pct: formatPercent(equityPct, { fractionDigits: 0 }, locale) })}
          </p>
        </div>

        {updateDebt.isError && (
          <p role="alert" className="text-sm text-destructive">
            {formatApiError(updateDebt.error, t, 'property.financing.error')}
          </p>
        )}

        {line.loans.length > 0 && (
          <ul className="space-y-2 border-t pt-3">
            {line.loans.map(loan => (
              <li key={loan.accountId} className="flex items-center justify-between gap-3">
                <button
                  type="button"
                  onClick={() => navigate(`/accounts/${loan.accountId}`, { state: buildBackState(location) })}
                  className="flex min-w-0 flex-1 items-center justify-between gap-3 rounded-lg px-2 py-1.5 text-left hover:bg-muted/40"
                >
                  <span className="min-w-0">
                    <span className="block truncate text-sm font-medium">{loan.name}</span>
                    {loan.lenderName && (
                      <span className="block truncate text-xs text-muted-foreground">{loan.lenderName}</span>
                    )}
                  </span>
                  <span className="shrink-0 text-right">
                    <CurrencyDisplay value={loan.outstandingBalance} className="text-sm tabular-nums" />
                    {loan.endDate && (
                      <span className="block text-xs text-muted-foreground">
                        {capitalizeFirst(new Intl.DateTimeFormat(locale, { month: 'short', year: 'numeric' }).format(toDate(loan.endDate)), locale)}
                      </span>
                    )}
                  </span>
                </button>
                {canEdit
                  && loansById.get(loan.accountId)?.isOwner !== false
                  && loansById.get(loan.accountId)?.debt
                  && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => detach(loan)}
                      disabled={updateDebt.isPending}
                    >
                      {t('property.financing.detach')}
                    </Button>
                  )}
              </li>
            ))}
          </ul>
        )}

        {attachable.length > 0 && (
          <div className="space-y-2 border-t pt-3">
            <p className="text-sm font-medium">{t('property.financing.attachable')}</p>
            <p className="text-xs text-muted-foreground">{t('property.financing.attachableHint')}</p>
            <ul className="space-y-2">
              {attachable.map(loan => (
                <li key={loan.id} className="flex items-center justify-between gap-3">
                  <span className="min-w-0">
                    <span className="block truncate text-sm font-medium">{loan.name}</span>
                    {loan.debt?.lenderName && (
                      <span className="block truncate text-xs text-muted-foreground">{loan.debt.lenderName}</span>
                    )}
                  </span>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => attach(loan)}
                    disabled={updateDebt.isPending}
                  >
                    {t('property.financing.attach')}
                  </Button>
                </li>
              ))}
            </ul>
          </div>
        )}
      </CardContent>
    </Card>
  )
}

function Stat({ label, value, className = '' }: {
  label: string; value: React.ReactNode; className?: string
}) {
  return (
    <div className="flex flex-col">
      <span className="text-xs text-muted-foreground">{label}</span>
      <span className={`text-base font-semibold tabular-nums ${className}`}>{value}</span>
    </div>
  )
}
