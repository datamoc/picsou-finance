import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Text } from '@astryxdesign/core/Text'
import { useMoney } from '@/hooks/use-money'
import { signedAmountClass } from '@/lib/money'
import { cn } from '@/lib/utils'
import { ASSET_GROUP_OF, assetGroupLabelKey, type AssetGroup } from '@/features/accounts/asset-groups'
import type { NetWorthPoint } from '@/features/history/api'
import type { Account } from '@/types/api'
import { netWorthContribution } from './account-list'

interface VariationDecompositionProps {
  /** The selection's accounts, as the summary above totals them. */
  accounts: readonly Account[]
  /** The period's first reading, with its per-account totals. */
  first: NetWorthPoint
}

/**
 * Where the period's change came from, family by family: each account's living balance against
 * its reading at the period's first day, summed per account family. The bars share the summary's
 * own endpoints, so they add up to the change the headline states — a loan paid down reads as a
 * gain, a property written down as a loss. Amounts stay text beside the bars: an axis would need
 * the money formatter, and the labelled bars already say the figure.
 */
export function VariationDecomposition({ accounts, first }: VariationDecompositionProps) {
  const { t } = useTranslation()
  const money = useMoney()

  const rows = useMemo(() => {
    const byGroup = new Map<AssetGroup, number>()
    for (const account of accounts) {
      // No reading at the period's first day: the account is new since, and its whole balance
      // is the change, as the headline's own delta counts it.
      const start = first.accounts?.[String(account.id)]?.total ?? 0
      const delta = netWorthContribution(account) - start
      if (delta === 0) continue
      const group = ASSET_GROUP_OF[account.type]
      byGroup.set(group, (byGroup.get(group) ?? 0) + delta)
    }
    return [...byGroup.entries()]
      .map(([group, delta]) => ({ group, delta }))
      .sort((a, b) => b.delta - a.delta)
  }, [accounts, first])

  if (rows.length === 0) return null
  const max = Math.max(...rows.map((row) => Math.abs(row.delta)))

  return (
    <div className="border-t border-border pt-4">
      <Text weight="medium">{t('accounts.variation.title')}</Text>
      <Text type="supporting" color="secondary">{t('accounts.variation.hint')}</Text>
      <ul className="mt-3 flex flex-col gap-2">
        {rows.map(({ group, delta }) => (
          <li key={group} className="flex items-center gap-3">
            <Text type="supporting" color="secondary" className="w-32 shrink-0 truncate @[34rem]:w-44">
              {t(assetGroupLabelKey(group))}
            </Text>
            {/* A zero line down the middle: gains grow right, losses left, as the change above
                the curve reads. */}
            <div className="relative h-2.5 min-w-0 flex-1" aria-hidden>
              <div className="absolute inset-y-0 left-1/2 w-px bg-border" />
              <div
                className={cn(
                  'absolute inset-y-0 rounded-full',
                  delta >= 0 ? 'left-1/2 bg-primary' : 'right-1/2 bg-destructive',
                )}
                style={{ width: `${(Math.abs(delta) / max) * 50}%` }}
              />
            </div>
            <Text
              weight="medium"
              hasTabularNumbers
              className={cn('w-24 shrink-0 text-right', signedAmountClass(delta))}
            >
              {delta > 0 ? '+' : ''}
              {money.amount(delta, undefined, { maximumFractionDigits: 0 })}
            </Text>
          </li>
        ))}
      </ul>
    </div>
  )
}
