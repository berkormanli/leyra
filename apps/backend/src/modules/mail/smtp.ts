import { connect as connectTcp, type Socket } from "node:net";
import { connect as connectTls } from "node:tls";

export interface MailMessage {
  from: string;
  to: string;
  subject: string;
  text: string;
}

export interface SmtpOptions {
  host: string;
  port: number;
  /** Implicit TLS from the first byte (usually port 465). */
  secure?: boolean;
  /** When set, the client logs in with AUTH PLAIN after EHLO. */
  user?: string;
  pass?: string;
  timeoutMs?: number;
}

const extractAddress = (value: string) => value.match(/<([^>]+)>/)?.[1] ?? value.trim();
const sanitizeHeader = (value: string) => value.replace(/[\r\n]+/g, " ");

/**
 * Small SMTP client. Without options it talks plain SMTP to a local relay such as
 * MailHog. With `secure` it uses implicit TLS, and with `user` it sends AUTH PLAIN,
 * which covers hosted providers on port 465. STARTTLS (port 587) is not supported.
 */
export const sendSmtp = (opts: SmtpOptions, msg: MailMessage): Promise<void> =>
  new Promise((resolve, reject) => {
    const { host, port, secure = false, user, pass = "", timeoutMs = 5000 } = opts;
    const socket: Socket = secure ? connectTls({ host, port, servername: host }) : connectTcp({ host, port });
    let buffer = "";
    let step = 0;
    let settled = false;
    const body = [
      `From: ${sanitizeHeader(msg.from)}`,
      `To: ${sanitizeHeader(msg.to)}`,
      `Subject: ${sanitizeHeader(msg.subject)}`,
      "MIME-Version: 1.0",
      "Content-Type: text/plain; charset=utf-8",
      "",
      msg.text.replace(/\r?\n/g, "\r\n").replace(/^\./gm, "..")
    ].join("\r\n");
    const commands = [
      `EHLO leyra.local`,
      ...(user ? [`AUTH PLAIN ${Buffer.from(`\0${user}\0${pass}`, "utf8").toString("base64")}`] : []),
      `MAIL FROM:<${extractAddress(msg.from)}>`,
      `RCPT TO:<${extractAddress(msg.to)}>`,
      "DATA",
      `${body}\r\n.`,
      "QUIT"
    ];
    const fail = (err: Error) => {
      if (settled) return;
      settled = true;
      socket.destroy();
      reject(err);
    };
    const done = () => {
      if (settled) return;
      settled = true;
      resolve();
    };
    socket.setTimeout(timeoutMs, () => fail(new Error("smtp timeout")));
    socket.on("error", fail);
    socket.on("data", (chunk) => {
      buffer += chunk.toString("utf8");
      const lines = buffer.split("\r\n");
      buffer = lines.pop() ?? "";
      for (const line of lines) {
        if (/^\d{3}-/.test(line)) continue; // multi-line reply continuation
        const code = Number(line.slice(0, 3));
        if (code >= 400) return fail(new Error(`smtp error: ${line}`));
        if (step < commands.length) {
          socket.write(`${commands[step]}\r\n`);
          step += 1;
        } else {
          socket.end();
          done();
        }
      }
    });
    socket.on("close", () => {
      if (step >= commands.length) done();
      else fail(new Error("smtp connection closed early"));
    });
  });
