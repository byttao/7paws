// Isolate the fork's release stream from upstream v* tags and native-only builds.
export const revision = 4;
const enhanced = /^ai-v(\d+\.\d+\.\d+-ai\.(\d+))$/;
export function parts(value: string): number[] {
  return value.replace(/^v/i, "").split(/\.|-ai\./).map((part) => Number(part) || 0);
}
export function isNewerVersion(remote: string, current: string): boolean {
  const a=parts(remote), b=parts(current);
  for(let i=0; i<Math.max(a.length, b.length); i++) {
    if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0);
  }
  return false;
}
export async function fetchLatestVersion(signal: AbortSignal): Promise<string | null> {
  const res = await fetch("https://api.github.com/repos/byttao/7paws/releases?per_page=100", {
    signal, headers: { Accept: "application/vnd.github+json" },
  });
  if(!res.ok) return null;
  const releases = await res.json() as {tag_name:string;draft:boolean;prerelease:boolean}[];
  let latest = "";
  for(const release of releases) {
    if(release.draft || release.prerelease) continue;
    const match = enhanced.exec(release.tag_name);
    if(match && (!latest || isNewerVersion(match[1],latest))) latest = match[1];
  }
  return latest ? "v"+latest : null;
}
