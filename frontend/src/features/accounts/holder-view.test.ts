import { act, renderHook } from '@testing-library/react'
import { beforeEach, describe, expect, it } from 'vitest'
import { useProfileStore } from '@/stores/profile-store'
import type { Account } from '@/types/api'
import { isHeldBy, useHolderView } from './holder-view'

const me = { memberId: 1, displayName: 'Camille', avatarColor: '#6366f1' }
const other = { memberId: 2, displayName: 'Sacha', avatarColor: '#22c55e' }
const mine = { id: 1, holders: [me] } as Account
const joint = { id: 2, holders: [me, other] } as Account

describe('useHolderView', () => {
  beforeEach(() => useProfileStore.getState().reset())

  it('keeps the pick across pages', () => {
    const first = renderHook(() => useHolderView([mine, joint]))
    act(() => first.result.current.setHolderId(other.memberId))
    const second = renderHook(() => useHolderView([mine, joint]))
    expect(second.result.current.holderId).toBe(other.memberId)
    expect([mine, joint].filter((a) => isHeldBy(a, other.memberId))).toEqual([joint])
  })

  it('shows everyone when the picked holder is no longer named', () => {
    useProfileStore.getState().setHolderId(other.memberId)
    const { result } = renderHook(() => useHolderView([mine]))
    expect(result.current.holderId).toBeNull()
  })

  it('forgets the pick when the profile changes', () => {
    useProfileStore.getState().setHolderId(other.memberId)
    useProfileStore.getState().setActiveMember(3)
    expect(useProfileStore.getState().holderId).toBeNull()
  })
})
