import '@testing-library/jest-dom/vitest'
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import type { Account } from '@/types/api'

const mutate = vi.fn()
const roster = vi.fn()
let role = 'ADMIN'

vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (key: string) => key }) }))
vi.mock('@/features/accounts/hooks', () => ({
  useUpdateHolders: () => ({ mutate, isPending: false, isError: false }),
}))
vi.mock('@/features/family/hooks', () => ({ useFamilyMembers: () => ({ data: roster() }) }))
vi.mock('@/stores/auth-store', () => ({
  useAuthStore: (select: (state: { user: { role: string } }) => unknown) => select({ user: { role } }),
}))

const { HoldersEditor } = await import('./HoldersEditor')

const camille = { id: 1, displayName: 'Camille', avatarColor: '#6366f1' }
const sacha = { id: 2, displayName: 'Sacha', avatarColor: '#22c55e' }
const account = {
  id: 7,
  isOwner: true,
  holders: [{ memberId: 1, displayName: 'Camille', avatarColor: '#6366f1' }],
} as Account

describe('HoldersEditor', () => {
  beforeEach(() => {
    mutate.mockReset()
    roster.mockReturnValue([camille, sacha])
    role = 'ADMIN'
  })

  it('saves the checked members', () => {
    render(<HoldersEditor account={account} />)
    fireEvent.click(screen.getByRole('checkbox', { name: 'Sacha' }))
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))

    expect(mutate).toHaveBeenCalledWith({ id: 7, memberIds: [1, 2] })
  })

  it('cannot save an account in nobody\'s name', () => {
    render(<HoldersEditor account={account} />)
    fireEvent.click(screen.getByRole('checkbox', { name: 'Camille' }))

    expect(screen.getByRole('button', { name: 'common.save' })).toBeDisabled()
  })

  it('is absent for a non-administrator and for a household of one', () => {
    role = 'MEMBER'
    const first = render(<HoldersEditor account={account} />)
    expect(first.container).toBeEmptyDOMElement()

    role = 'ADMIN'
    roster.mockReturnValue([camille])
    expect(render(<HoldersEditor account={account} />).container).toBeEmptyDOMElement()
  })
})
