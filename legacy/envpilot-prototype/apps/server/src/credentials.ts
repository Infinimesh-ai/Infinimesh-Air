import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

const algorithm = "aes-256-gcm";
const additionalData = Buffer.from("envpilot-credential-v1");

export interface CredentialVault {
  encrypt(value: string): string;
  decrypt(encryptedValue: string): string;
}

export async function loadCredentialVault(dataDirectory: string): Promise<CredentialVault> {
  await mkdir(dataDirectory, { recursive: true, mode: 0o700 });
  const keyPath = join(dataDirectory, "credential-master-key");
  let key: Buffer;
  try {
    key = await readFile(keyPath);
  } catch {
    key = randomBytes(32);
    await writeFile(keyPath, key, { mode: 0o600 });
  }
  if (key.length !== 32) throw new Error("Credential master key must be exactly 32 bytes.");

  return {
    encrypt(value: string): string {
      const iv = randomBytes(12);
      const cipher = createCipheriv(algorithm, key, iv);
      cipher.setAAD(additionalData);
      const encrypted = Buffer.concat([cipher.update(value, "utf8"), cipher.final()]);
      const tag = cipher.getAuthTag();
      return ["v1", iv.toString("base64url"), tag.toString("base64url"), encrypted.toString("base64url")].join(":");
    },
    decrypt(encryptedValue: string): string {
      const [version, ivValue, tagValue, ciphertextValue] = encryptedValue.split(":");
      if (version !== "v1" || !ivValue || !tagValue || ciphertextValue === undefined) {
        throw new Error("Unsupported encrypted credential format.");
      }
      const decipher = createDecipheriv(algorithm, key, Buffer.from(ivValue, "base64url"));
      decipher.setAAD(additionalData);
      decipher.setAuthTag(Buffer.from(tagValue, "base64url"));
      return Buffer.concat([
        decipher.update(Buffer.from(ciphertextValue, "base64url")),
        decipher.final(),
      ]).toString("utf8");
    },
  };
}
