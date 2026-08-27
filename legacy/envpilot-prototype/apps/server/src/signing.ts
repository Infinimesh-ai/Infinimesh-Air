import { generateKeyPairSync, sign } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { stableStringify } from "@envpilot/protocol";

export interface SigningIdentity {
  publicKey: string;
  signPayload(payload: unknown): string;
}

export async function loadSigningIdentity(dataDirectory: string): Promise<SigningIdentity> {
  await mkdir(dataDirectory, { recursive: true, mode: 0o700 });
  const privateKeyPath = join(dataDirectory, "server-signing-private.pem");
  const publicKeyPath = join(dataDirectory, "server-signing-public.pem");
  let privateKey: string;
  let publicKey: string;

  try {
    [privateKey, publicKey] = await Promise.all([
      readFile(privateKeyPath, "utf8"),
      readFile(publicKeyPath, "utf8"),
    ]);
  } catch {
    const generated = generateKeyPairSync("ed25519", {
      privateKeyEncoding: { type: "pkcs8", format: "pem" },
      publicKeyEncoding: { type: "spki", format: "pem" },
    });
    privateKey = generated.privateKey;
    publicKey = generated.publicKey;
    await Promise.all([
      writeFile(privateKeyPath, privateKey, { mode: 0o600 }),
      writeFile(publicKeyPath, publicKey, { mode: 0o644 }),
    ]);
  }

  return {
    publicKey,
    signPayload(payload: unknown) {
      return sign(null, Buffer.from(stableStringify(payload)), privateKey).toString("base64");
    },
  };
}
