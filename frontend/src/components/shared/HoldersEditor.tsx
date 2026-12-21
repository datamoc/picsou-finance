import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { Label } from '@/components/ui/label'
import { useUpdateHolders } from '@/features/accounts/hooks'
import { useFamilyMembers } from '@/features/family/hooks'
import { formatApiError } from '@/lib/errors'
import { useAuthStore } from '@/stores/auth-store'
import type { FamilyMemberItem } from '@/features/family/api'
import type { Account } from '@/types/api'

/** Picks whose name an account is in, among the family's profiles. */
export function HoldersEditor({ account }: { account: Account }) {
  // The roster is admin-only (403 otherwise), so only an administrator gets the picker.
  const isAdmin = useAuthStore(s => s.user?.role) === 'ADMIN'
  const { data: roster = [] } = useFamilyMembers({ enabled: isAdmin })

  if (!isAdmin || account.isOwner === false || roster.length < 2) return null

  // Remounting on the saved list seeds the boxes from it (docs/conventions/frontend.md).
  const saved = (account.holders ?? []).map(h => h.memberId)
  return <HoldersForm key={`${account.id}-${saved.join(',')}`} accountId={account.id} roster={roster} saved={saved} />
}

function HoldersForm({ accountId, roster, saved }: {
  accountId: number
  roster: FamilyMemberItem[]
  saved: number[]
}) {
  const { t } = useTranslation()
  const update = useUpdateHolders()
  const [checked, setChecked] = useState<number[]>(saved)

  return (
    <Card>
      <CardHeader className="pb-3">
        <CardTitle className="text-base">{t('accounts.holders.title')}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <p className="text-sm text-muted-foreground">{t('accounts.holders.hint')}</p>
        <div className="space-y-2">
          {roster.map(member => (
            <div key={member.id} className="flex items-center gap-3">
              <Checkbox
                id={`holder-${member.id}`}
                checked={checked.includes(member.id)}
                onCheckedChange={value => setChecked(previous =>
                  value === true ? [...previous, member.id] : previous.filter(id => id !== member.id))}
              />
              <span
                className="size-3 shrink-0 rounded-full"
                style={{ backgroundColor: member.avatarColor }}
                aria-hidden
              />
              <Label htmlFor={`holder-${member.id}`} className="flex-1">{member.displayName}</Label>
            </div>
          ))}
        </div>
        {update.isError && (
          <p role="alert" className="text-sm text-destructive">
            {formatApiError(update.error, t, 'accounts.holders.saveError')}
          </p>
        )}
        <div className="flex justify-end">
          <Button size="sm" onClick={() => update.mutate({ id: accountId, memberIds: checked })} disabled={update.isPending || checked.length === 0}>
            {update.isPending ? t('common.loading') : t('common.save')}
          </Button>
        </div>
      </CardContent>
    </Card>
  )
}
