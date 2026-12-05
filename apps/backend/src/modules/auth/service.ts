import { and, eq, isNull } from "drizzle-orm";
import { magicLinks, refreshTokens, users } from "@leyra/db/src/schema";
import { db } from "../../db";
import { config } from "../../config";
import { badRequest, conflict, HttpError, unauthorized } from "../../http";
import { createOpaqueToken, hashToken, signAccessToken } from "./tokens";
import { sendMail } from "../mail/mailer";

export interface PublicUser {
  id: string;
  email: string;
  name: string | null;
}

export interface IssuedTokens {
  token: string;
  refresh: string;
  expiresIn: number;
  user: PublicUser;
}

const EMAIL_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
// Dummy hash so unknown-email logins cost the same as real ones.
let dummyHash: Promise<string> | null = null;

export const normalizeEmail = (email: string) => {
  const normalized = email.trim().toLowerCase();
  if (!EMAIL_RE.test(normalized) || normalized.length > 254) throw badRequest("valid email required");
  return normalized;
};

const toPublic = (u: { id: string; email: string; name: string | null }): PublicUser => ({ id: u.id, email: u.email, name: u.name });

export class AuthService {
  async register(input: { email: string; password: string; name?: string }, userAgent?: string): Promise<IssuedTokens> {
    if (config.auth.signupDisabled) {
      throw new HttpError(403, "signup_disabled", "self-registration is disabled on this server; ask an administrator for an invitation");
    }
    const email = normalizeEmail(input.email);
    this.assertPassword(input.password);
    const existing = await this.findByEmail(email);
    if (existing) throw conflict("an account with this email already exists");
    const passwordHash = await Bun.password.hash(input.password);
    const [user] = await db
      .insert(users)
      .values({ email, name: input.name?.trim() || email.split("@")[0], passwordHash })
      .returning();
    return this.issueTokens(user, undefined, userAgent);
  }

  async login(input: { email: string; password: string }, userAgent?: string): Promise<IssuedTokens> {
    const email = normalizeEmail(input.email);
    const user = await this.findByEmail(email);
    if (!user?.passwordHash) {
      dummyHash ??= Bun.password.hash("leyra-dummy-password");
      await Bun.password.verify(input.password || "x", await dummyHash);
      throw unauthorized("invalid email or password");
    }
    const ok = await Bun.password.verify(input.password, user.passwordHash);
    if (!ok) throw unauthorized("invalid email or password");
    return this.issueTokens(user, undefined, userAgent);
  }

  /** Creates (or reuses) the user and emails a single-use login link. Never reveals whether the email exists. */
  async requestMagicLink(rawEmail: string): Promise<{ status: "sent"; devLink?: string }> {
    const email = normalizeEmail(rawEmail);
    let user = await this.findByEmail(email);
    if (!user && config.auth.signupDisabled) return { status: "sent" };
    if (!user) {
      [user] = await db.insert(users).values({ email, name: email.split("@")[0] }).returning();
    }
    const token = createOpaqueToken();
    await db.insert(magicLinks).values({
      userId: user.id,
      tokenHash: hashToken(token),
      expiresAt: new Date(Date.now() + config.auth.magicLinkTtlSeconds * 1000)
    });
    const link = `${config.appUrl}/login/magic?token=${encodeURIComponent(token)}`;
    await sendMail({
      to: email,
      subject: "Your Leyra sign-in link",
      text: `Sign in to Leyra: ${link}\n\nThis link expires in ${Math.round(config.auth.magicLinkTtlSeconds / 60)} minutes.`
    });
    return config.auth.exposeDevLinks ? { status: "sent", devLink: link } : { status: "sent" };
  }

  async verifyMagicLink(token: string, userAgent?: string): Promise<IssuedTokens> {
    const now = new Date();
    const [link] = await db
      .update(magicLinks)
      .set({ usedAt: now })
      .where(and(eq(magicLinks.tokenHash, hashToken(token)), isNull(magicLinks.usedAt)))
      .returning();
    if (!link || link.expiresAt < now) throw unauthorized("magic link is invalid or expired");
    const [user] = await db.select().from(users).where(eq(users.id, link.userId)).limit(1);
    if (!user) throw unauthorized("magic link is invalid or expired");
    return this.issueTokens(user, undefined, userAgent);
  }

  /**
   * Rotates a refresh token. Presenting an already-rotated token is treated as theft:
   * the whole token family is revoked.
   */
  async refresh(rawToken: string, userAgent?: string): Promise<IssuedTokens> {
    const [record] = await db.select().from(refreshTokens).where(eq(refreshTokens.tokenHash, hashToken(rawToken))).limit(1);
    if (!record) throw unauthorized("invalid refresh token");
    if (record.revokedAt) {
      await db
        .update(refreshTokens)
        .set({ revokedAt: new Date() })
        .where(and(eq(refreshTokens.familyId, record.familyId), isNull(refreshTokens.revokedAt)));
      throw new HttpError(401, "refresh_reused", "refresh token reuse detected; please sign in again");
    }
    if (record.expiresAt < new Date()) throw unauthorized("refresh token expired");
    const [user] = await db.select().from(users).where(eq(users.id, record.userId)).limit(1);
    if (!user) throw unauthorized("invalid refresh token");
    const issued = await this.issueTokens(user, record.familyId, userAgent);
    const [next] = await db.select({ id: refreshTokens.id }).from(refreshTokens).where(eq(refreshTokens.tokenHash, hashToken(issued.refresh)));
    const [revoked] = await db
      .update(refreshTokens)
      .set({ revokedAt: new Date(), replacedBy: next?.id })
      .where(and(eq(refreshTokens.id, record.id), isNull(refreshTokens.revokedAt)))
      .returning({ id: refreshTokens.id });
    if (!revoked) {
      // Lost a race with a concurrent rotation of the same token: treat as reuse.
      await db.update(refreshTokens).set({ revokedAt: new Date() }).where(eq(refreshTokens.familyId, record.familyId));
      throw new HttpError(401, "refresh_reused", "refresh token reuse detected; please sign in again");
    }
    return issued;
  }

  async logout(rawToken: string | undefined) {
    if (!rawToken) return;
    const [record] = await db.select().from(refreshTokens).where(eq(refreshTokens.tokenHash, hashToken(rawToken))).limit(1);
    if (!record) return;
    await db
      .update(refreshTokens)
      .set({ revokedAt: new Date() })
      .where(and(eq(refreshTokens.familyId, record.familyId), isNull(refreshTokens.revokedAt)));
  }

  async getUser(id: string): Promise<PublicUser | null> {
    const [user] = await db.select().from(users).where(eq(users.id, id)).limit(1);
    return user ? toPublic(user) : null;
  }

  async updateProfile(id: string, input: { name?: string; currentPassword?: string; newPassword?: string }) {
    const [user] = await db.select().from(users).where(eq(users.id, id)).limit(1);
    if (!user) throw unauthorized();
    const patch: Partial<typeof users.$inferInsert> = {};
    if (input.name !== undefined) {
      const name = input.name.trim();
      if (!name || name.length > 120) throw badRequest("name must be 1-120 characters");
      patch.name = name;
    }
    if (input.newPassword !== undefined) {
      this.assertPassword(input.newPassword);
      if (user.passwordHash) {
        const ok = input.currentPassword ? await Bun.password.verify(input.currentPassword, user.passwordHash) : false;
        if (!ok) throw unauthorized("current password is incorrect");
      }
      patch.passwordHash = await Bun.password.hash(input.newPassword);
    }
    if (Object.keys(patch).length === 0) return toPublic(user);
    const [updated] = await db.update(users).set(patch).where(eq(users.id, id)).returning();
    if (patch.passwordHash) {
      // Changing the password signs out every other session.
      await db.update(refreshTokens).set({ revokedAt: new Date() }).where(and(eq(refreshTokens.userId, id), isNull(refreshTokens.revokedAt)));
    }
    return toPublic(updated);
  }

  /** Starts a normal session for an already-authenticated user (Pulsar Hub sign-in). */
  startSession(user: { id: string; email: string; name: string | null }, userAgent?: string): Promise<IssuedTokens> {
    return this.issueTokens(user, undefined, userAgent);
  }

  async findByEmail(email: string) {
    const [user] = await db.select().from(users).where(eq(users.email, email)).limit(1);
    return user ?? null;
  }

  private assertPassword(password: unknown) {
    if (typeof password !== "string" || password.length < config.auth.minPasswordLength) {
      throw badRequest(`password must be at least ${config.auth.minPasswordLength} characters`);
    }
    if (password.length > 512) throw badRequest("password too long");
  }

  private async issueTokens(
    user: { id: string; email: string; name: string | null },
    familyId: string = crypto.randomUUID(),
    userAgent?: string
  ): Promise<IssuedTokens> {
    const token = await signAccessToken(user);
    const refresh = createOpaqueToken();
    await db.insert(refreshTokens).values({
      userId: user.id,
      tokenHash: hashToken(refresh),
      familyId,
      expiresAt: new Date(Date.now() + config.auth.refreshTtlSeconds * 1000),
      userAgent: userAgent?.slice(0, 255)
    });
    return { token, refresh, expiresIn: config.auth.accessTtlSeconds, user: toPublic(user) };
  }
}

export const authService = new AuthService();
