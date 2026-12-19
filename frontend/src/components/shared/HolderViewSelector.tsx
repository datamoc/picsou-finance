import { useTranslation } from 'react-i18next'
import { Button } from '@astryxdesign/core/Button'
import type { useHolderView } from '@/features/accounts/holder-view'

/** One button per holder once several people share the accounts, and one for everyone. */
export function HolderViewSelector({ holders, holderId, setHolderId }: ReturnType<typeof useHolderView>) {
  const { t } = useTranslation()
  if (holders.length < 2) return null
  return (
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
  )
}
