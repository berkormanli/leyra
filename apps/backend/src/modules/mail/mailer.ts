import { config } from "../../config";
import { logger } from "../../logger";
import { sendSmtp } from "./smtp";

export interface OutgoingMail {
  to: string;
  subject: string;
  text: string;
}

/** Sent mails are kept in memory in tests for assertions. */
export const outbox: OutgoingMail[] = [];

export const sendMail = async (mail: OutgoingMail) => {
  if (config.isTest || !config.mail.host) {
    outbox.push(mail);
    if (!config.isTest) logger.info("mail (no SMTP configured)", { to: mail.to, subject: mail.subject, text: mail.text });
    return;
  }
  try {
    await sendSmtp(
      { host: config.mail.host, port: config.mail.port, secure: config.mail.secure, user: config.mail.user || undefined, pass: config.mail.pass },
      { ...mail, from: config.mail.from }
    );
  } catch (err) {
    logger.error("mail delivery failed", { to: mail.to, error: String(err) });
  }
};
