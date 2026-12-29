import type { InternetConfig } from '../types.ts';

function parse(address: string): URL | null {
  try {
    const url = new URL(address.trim());
    return (url.protocol === 'http:' || url.protocol === 'https:') && url.hostname ? url : null;
  } catch {
    return null;
  }
}

export const isWebAddress = (address: string): boolean => parse(address) !== null;

/** The site of an address, or the address itself when it cannot be told. */
export function hostOf(address: string): string {
  return parse(address)?.hostname.replace(/^www\./, '') ?? address;
}

/** What is still missing before searching can be saved or tried, or null. */
export function searchUnfinished(settings: InternetConfig): string | null {
  if (!settings.search) return null;
  if (settings.search_service === 'searxng' && !isWebAddress(settings.searxng_url)) {
    return 'enter the address of your SearXNG server, starting with http:// or https://.';
  }
  if (settings.search_service === 'tavily' && !settings.tavily_key.trim()) {
    return 'enter your Tavily key.';
  }
  return null;
}
