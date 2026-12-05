/**
 * Pulsar Hub sign-in assertions: a TypeScript port of pulsar-hub-api/internal/hubsso/hubsso.go
 * (keep the two in step).
 *
 * The Hub's gateway adds X-Pulsar-Hub-Assertion to every request it forwards to a product. The
 * value is "<payload>.<signature>": payload is base64url (no padding) JSON (Assertion), signature
 * is lowercase hex HMAC-SHA256 of the payload string with the secret the Hub and the product share
 * (HUB_SSO_SECRET here LEYRA_HUB_SSO_SECRET). A product trusts it only when it has that secret set,
 * and only for the audience that is its own id ("leyra").
 */
import { createHmac, timingSafeEqual } from "node:crypto";

/** The request header the gateway sets. */
export const HUB_ASSERTION_HEADER = "X-Pulsar-Hub-Assertion";

/** How long an assertion is valid after it was issued, in seconds. */
export const MAX_AGE_SECONDS = 120;

/** Who is signed in to the Hub. Field order matches the Go struct (and so its JSON). */
export interface Assertion {
  /** Always "pulsar-hub". */
  iss: string;
  /** The product id, e.g. "leyra". */
  aud: string;
  /** Stable id at the identity provider. */
  sub: string;
  email: string;
  name: string;
  groups?: string[];
  /** The Hub's suggestion for a new member: "admin" for the Hub admin group, otherwise "member". */
  role: string;
  iat: number;
  exp: number;
}

export type HubSsoErrorKind = "missing" | "invalid" | "expired" | "audience";

const MESSAGES: Record<HubSsoErrorKind, string> = {
  missing: "hubsso: no assertion",
  invalid: "hubsso: invalid assertion",
  expired: "hubsso: assertion expired",
  audience: "hubsso: assertion is for another product"
};

export class HubSsoError extends Error {
  constructor(public kind: HubSsoErrorKind) {
    super(MESSAGES[kind]);
  }
}

const mac = (secret: string | Uint8Array, payload: string) => createHmac("sha256", secret).update(payload).digest("hex");

/** JSON like Go's encoding/json: <, >, & and U+2028/U+2029 are \u-escaped. */
const goJson = (value: unknown) =>
  JSON.stringify(value).replace(/[<>&\u2028\u2029]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);

/** Returns the header value for `a` (iss is always set to "pulsar-hub"). */
export const sign = (secret: string | Uint8Array, a: Omit<Assertion, "iss"> & { iss?: string }): string => {
  if (secret.length === 0) throw new Error("hubsso: empty secret");
  const ordered: Assertion = {
    iss: "pulsar-hub",
    aud: a.aud,
    sub: a.sub,
    email: a.email,
    name: a.name,
    ...(a.groups && a.groups.length > 0 ? { groups: a.groups } : {}),
    role: a.role,
    iat: a.iat,
    exp: a.exp
  };
  const payload = Buffer.from(goJson(ordered), "utf8").toString("base64url");
  return `${payload}.${mac(secret, payload)}`;
};

const constantTimeEqual = (a: string, b: string) => {
  const x = Buffer.from(a, "utf8");
  const y = Buffer.from(b, "utf8");
  return x.length === y.length && timingSafeEqual(x, y);
};

const isInt = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

/** Checks `value` and returns its assertion for `audience`; throws HubSsoError. */
export const verify = (secret: string | Uint8Array, audience: string, value: string | null | undefined, now: Date = new Date()): Assertion => {
  if (!value) throw new HubSsoError("missing");
  if (secret.length === 0) throw new HubSsoError("invalid");
  const dot = value.indexOf(".");
  if (dot === -1) throw new HubSsoError("invalid");
  const payload = value.slice(0, dot);
  const sig = value.slice(dot + 1);
  if (!constantTimeEqual(sig, mac(secret, payload))) throw new HubSsoError("invalid");
  let a: Partial<Assertion>;
  try {
    if (!/^[A-Za-z0-9_-]*$/.test(payload)) throw new Error("not base64url");
    a = JSON.parse(Buffer.from(payload, "base64url").toString("utf8"));
  } catch {
    throw new HubSsoError("invalid");
  }
  if (!a || typeof a !== "object" || a.iss !== "pulsar-hub" || typeof a.email !== "string" || a.email === "") throw new HubSsoError("invalid");
  if (a.aud !== audience) throw new HubSsoError("audience");
  const iat = isInt(a.iat) ? Math.trunc(a.iat) : 0;
  const exp = isInt(a.exp) ? Math.trunc(a.exp) : 0;
  const t = Math.floor(now.getTime() / 1000);
  if (exp < t || iat > t + 60 || exp - iat > MAX_AGE_SECONDS) throw new HubSsoError("expired");
  return {
    iss: a.iss,
    aud: a.aud,
    sub: typeof a.sub === "string" ? a.sub : "",
    email: a.email.trim().toLowerCase(),
    name: typeof a.name === "string" ? a.name : "",
    ...(Array.isArray(a.groups) ? { groups: a.groups.filter((g): g is string => typeof g === "string") } : {}),
    role: typeof a.role === "string" ? a.role : "",
    iat,
    exp
  };
};

/** Verifies the assertion on a request. */
export const fromRequest = (request: Request, secret: string | Uint8Array, audience: string, now?: Date) =>
  verify(secret, audience, request.headers.get(HUB_ASSERTION_HEADER), now);
