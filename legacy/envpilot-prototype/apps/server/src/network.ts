import type { DeviceNetwork, NetworkAttestation } from "@envpilot/protocol";
import ipaddr from "ipaddr.js";

type Address = ReturnType<typeof ipaddr.parse>;

interface CorporateNetwork {
  cidr: string;
  address: Address;
  prefixLength: number;
}

export interface NetworkPolicy {
  corporateNetworks: CorporateNetwork[];
  requireProbe: boolean;
}

export function createNetworkPolicy(
  rawCidrs: string | undefined,
  requireProbe: boolean,
): NetworkPolicy {
  const cidrs = (rawCidrs ?? "")
    .split(",")
    .map((value) => value.trim())
    .filter(Boolean);

  return {
    corporateNetworks: cidrs.map((cidr) => {
      try {
        const [address, prefixLength] = ipaddr.parseCIDR(cidr);
        return { cidr, address: normalizeAddress(address), prefixLength };
      } catch {
        throw new Error(`Invalid CIDR in ENVPILOT_CORPORATE_CIDRS: ${cidr}`);
      }
    }),
    requireProbe,
  };
}

export function evaluateDeviceNetwork(
  attestation: NetworkAttestation,
  requestAddress: string,
  policy: NetworkPolicy,
  checkedAt = new Date().toISOString(),
): DeviceNetwork {
  if (policy.corporateNetworks.length === 0) {
    return { state: "unconfigured", checkedAt };
  }

  const addresses = [...new Set([requestAddress, ...attestation.addresses])]
    .map(parseAddress)
    .filter((address): address is Address => address !== null);

  const matchedNetwork = policy.corporateNetworks.find((network) =>
    addresses.some((address) =>
      address.kind() === network.address.kind()
      && address.match(network.address, network.prefixLength),
    ),
  );

  if (!matchedNetwork || (policy.requireProbe && attestation.probeSucceeded !== true)) {
    return { state: "untrusted", checkedAt };
  }

  return {
    state: "trusted",
    checkedAt,
    matchedCidr: matchedNetwork.cidr,
  };
}

function parseAddress(value: string): Address | null {
  try {
    return normalizeAddress(ipaddr.parse(value));
  } catch {
    return null;
  }
}

function normalizeAddress(address: Address): Address {
  if (address.kind() !== "ipv6") return address;
  const ipv6Address = address as ReturnType<typeof ipaddr.IPv6.parse>;
  return ipv6Address.isIPv4MappedAddress()
    ? ipv6Address.toIPv4Address()
    : ipv6Address;
}
