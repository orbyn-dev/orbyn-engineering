import { create } from "zustand";

/** A temporary reading view. Never overwrite the user's saved sidebar preference. */
export const useFocusView = create<{ active: boolean; toggle(): void; leave(): void }>((set) => ({
  active: false,
  toggle: () => set((state) => ({ active: !state.active })),
  leave: () => set({ active: false }),
}));
