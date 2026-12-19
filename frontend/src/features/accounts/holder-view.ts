import { useMemo } from 'react'
import { useProfileStore } from '@/stores/profile-store'
import type { Account } from '@/types/api'

/**
 * The holders the accounts name and the one picked, kept across pages and restarts. A pick the
 * accounts no longer name, or a single holder, means everyone: nothing stays hidden unseen.
 */
export function useHolderView(accounts: Account[] | undefined) {
  const picked = useProfileStore((s) => s.holderId)
  const setHolderId = useProfileStore((s) => s.setHolderId)
  const holders = useMemo(() => {
    const byId = new Map((accounts ?? []).flatMap((a) => a.holders ?? []).map((h) => [h.memberId, h]))
    return [...byId.values()].sort((a, b) => a.memberId - b.memberId)
  }, [accounts])
  const holderId = holders.length > 1 && holders.some((h) => h.memberId === picked) ? picked : null
  return { holders, holderId, setHolderId }
}

export function isHeldBy(account: Account, holderId: number | null) {
  return holderId === null || (account.holders?.some((h) => h.memberId === holderId) ?? false)
}
