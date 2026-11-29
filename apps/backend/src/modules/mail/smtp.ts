import { connect, type Socket } from "node:net";

export interface MailMessage {
  from: string;
  to: string;
  subject: string;
  text: string;
}

const extractAddress = (value: string) => value.match(/<([^>]+)>/)?.[1] ?? value.trim();
const sanitizeHeader = (value: string) => value.replace(/[\r\n]+/g, " ");

/**
 * Minimal SMTP client (no AUTH/TLS) intended for local relays such as MailHog.
 * Resolves once the server accepts the message.
 */
export const sendSmtp = (host: string, port: number, msg: MailMessage, timeoutMs = 5000): Promise<void> =>
  new Promise((resolve, reject) => {
    const socket: Socket = connect({ host, port });
    let buffer = "";
    let step = 0;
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
      `MAIL FROM:<${extractAddress(msg.from)}>`,
      `RCPT TO:<${extractAddress(msg.to)}>`,
      "DATA",
      `${body}\r\n.`,
      "QUIT"
    ];
    const fail = (err: Error) => {
      socket.destroy();
      reject(err);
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
          resolve();
        }
      }
    });
    socket.on("close", () => {
      if (step >= commands.length) resolve();
    });
  });
