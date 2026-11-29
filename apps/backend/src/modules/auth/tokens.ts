import { SignJWT, jwtVerify, type JWTPayload } from "jose";
import { createHash, randomBytes } from "node:crypto";
import { config } from "../../config";

const secret = () => new TextEncoder().encode(config.auth.jwtSecret);

export interface AccessClaims extends JWTPayload {
  sub: string;
  email: string;
  name?: string | null;
  type: "access";
}

export const signAccessToken = async (user: { id: string; email: string; name?: string | null }) =>
  new SignJWT({ email: user.email, name: user.name ?? null, type: "access" })
    .setProtectedHeader({ alg: "HS256" })
    .setSubject(user.id)
    .setIssuedAt()
    .setExpirationTime(`${config.auth.accessTtlSeconds}s`)
    .sign(secret());

export const verifyAccessToken = async (token: string): Promise<AccessClaims> => {
  const { payload } = await jwtVerify(token, secret(), { algorithms: ["HS256"] });
  if (payload.type !== "access" || typeof payload.sub !== "string" || typeof payload.email !== "string") {
    throw new Error("invalid token type");
  }
  return payload as AccessClaims;
};

/** Opaque random token (refresh tokens, magic links). Only its hash is stored. */
export const createOpaqueToken = () => randomBytes(32).toString("base64url");
export const hashToken = (token: string) => createHash("sha256").update(token).digest("hex");
