- **Windows Hello unlock for the desktop password lock.** Inside Picsou Desktop on Windows,
  the login page offers unlocking with Windows Hello when Hello is available: the system
  prompt verifies the person, then the shell redeems a single-use, two-minute code for a
  normal session — the same cookies and the same `desktop.hello.unlocked` audit event as a
  password login. The password stays as an alternative, Hello never bypasses two-factor,
  and page scripts cannot mint codes (issuance requires the shell's per-launch token, not
  the gate cookie). Linux keeps the password for now.
