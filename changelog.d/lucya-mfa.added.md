- **Lucya second factor (authenticator app).** When a Lucya account asks for the
  verification code, the sign-in no longer stops at "second factor unsupported": the panel asks
  for the 6-digit code, posted to `/asv/espace-client/mfa/verifier` with the page's own CSRF
  token. The parked sign-in lives in memory only (session cookies, ten-minute expiry, one member,
  single use); a refused code keeps the attempt with the fresh token the page came back with.
  New error codes: `INVALID_OTP`, `AUTH_ATTEMPT_EXPIRED`.
