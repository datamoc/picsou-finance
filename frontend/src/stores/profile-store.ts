import { create } from 'zustand'
import { persist } from 'zustand/middleware'

interface ProfileState {
  activeMemberId: number | null
  viewMode: 'own' | 'managed' | 'family'
  /** The account holder the figures are narrowed to; null shows everyone's. */
  holderId: number | null
  setHolderId: (holderId: number | null) => void
  setActiveMember: (memberId: number | null) => void
  setViewMode: (mode: 'own' | 'managed' | 'family') => void
  reset: () => void
}

export const useProfileStore = create<ProfileState>()(
  persist(
    (set) => ({
      activeMemberId: null,
      viewMode: 'own',
      holderId: null,
      setHolderId: (holderId) => set({ holderId }),
      setActiveMember: (memberId) => set({ activeMemberId: memberId, viewMode: memberId ? 'managed' : 'own', holderId: null }),
      setViewMode: (mode) =>
        set(mode === 'family' ? { viewMode: mode, activeMemberId: null, holderId: null } : { viewMode: mode }),
      reset: () => set({ activeMemberId: null, viewMode: 'own', holderId: null }),
    }),
    { name: 'picsou-profile' }
  )
)
