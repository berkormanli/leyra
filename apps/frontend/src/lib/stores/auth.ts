/**
 * Access tokens live in memory only; the long-lived refresh token is an httpOnly cookie
 * the browser sends to /api/v1/auth/refresh (TECHNICAL_SOURCE_OF_TRUTH.md §3 Authentication model).
 */
class TokenStore {
  private token: string | null = null;
  private listeners = new Set<(token: string | null) => void>();

  get(): string | null {
    return this.token;
  }

  set(token: string | null) {
    this.token = token;
    for (const listener of this.listeners) listener(token);
  }

  subscribe(listener: (token: string | null) => void) {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}

export const tokenStore = new TokenStore();
