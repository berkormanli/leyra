import { stat } from "node:fs/promises";
import { join, resolve, sep } from "node:path";

/**
 * Static SPA handler (LEYRA_WEB_DIR): serves the built web app (pulsar-hub `products/leyra/dist`,
 * see `bun run build-web-hub`) from the API process. GET/HEAD requests outside /api/, /health and
 * /sync get the file under the directory when it exists, otherwise index.html so client-side routes
 * load (missing files under /assets/ are a 404 instead).
 */
export const isWebPath = (pathname: string) =>
  !(pathname === "/api" || pathname.startsWith("/api/") || pathname === "/health" || pathname.startsWith("/health/") || pathname === "/sync");

const isFile = async (path: string) => {
  try {
    return (await stat(path)).isFile();
  } catch {
    return false;
  }
};

const serve = (request: Request, path: string, cacheControl: string) => {
  const file = Bun.file(path);
  const headers = new Headers({ "cache-control": cacheControl, "content-type": file.type, "x-content-type-options": "nosniff" });
  if (request.method === "HEAD") {
    headers.set("content-length", String(file.size));
    return new Response(null, { status: 200, headers });
  }
  return new Response(file, { status: 200, headers });
};

/** Returns a handler that answers web requests, or null for everything it doesn't serve. */
export const createWebHandler = (dir: string) => {
  const root = resolve(dir);
  const index = join(root, "index.html");
  return async (request: Request): Promise<Response | null> => {
    if (request.method !== "GET" && request.method !== "HEAD") return null;
    const url = new URL(request.url);
    if (!isWebPath(url.pathname)) return null;
    let pathname: string;
    try {
      pathname = decodeURIComponent(url.pathname);
    } catch {
      return new Response("Bad Request", { status: 400 });
    }
    const target = resolve(root, `.${pathname}`);
    if (pathname.includes("\0") || (target !== root && !target.startsWith(root + sep))) {
      return new Response("Not Found", { status: 404 });
    }
    if (target !== root && target !== index && (await isFile(target))) {
      return serve(request, target, pathname.startsWith("/assets/") ? "public, max-age=31536000, immutable" : "public, max-age=300");
    }
    if (pathname.startsWith("/assets/")) return new Response("Not Found", { status: 404 });
    if (!(await isFile(index))) return null;
    return serve(request, index, "no-cache");
  };
};
