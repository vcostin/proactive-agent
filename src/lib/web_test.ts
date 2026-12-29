import { assertEquals } from 'jsr:@std/assert@1';
import type { InternetConfig } from '../types.ts';
import { hostOf, isWebAddress, searchUnfinished } from './web.ts';

Deno.test('the host is shown, and odd addresses do not throw', () => {
  assertEquals(hostOf('https://www.example.com/a?b=c'), 'example.com');
  assertEquals(hostOf('http://user:secret@example.org:8080/'), 'example.org');
  for (const odd of ['', 'not a link', 'http://', 'javascript:alert(1)']) assertEquals(hostOf(odd), odd);
});

Deno.test('only http and https are web addresses', () => {
  assertEquals(isWebAddress(' http://localhost:8888 '), true);
  assertEquals(isWebAddress('ftp://example.com'), false);
  assertEquals(isWebAddress('example.com'), false);
});

Deno.test('searching needs what its service needs, only while it is on', () => {
  const base: InternetConfig = {
    read_links: false, search: true, search_service: 'wikipedia', searxng_url: '', tavily_key: '',
  };
  assertEquals(searchUnfinished(base), null);
  assertEquals(typeof searchUnfinished({ ...base, search_service: 'searxng' }), 'string');
  assertEquals(searchUnfinished({ ...base, search_service: 'searxng', searxng_url: 'http://my.server' }), null);
  assertEquals(typeof searchUnfinished({ ...base, search_service: 'tavily', tavily_key: '  ' }), 'string');
  assertEquals(searchUnfinished({ ...base, search: false, search_service: 'tavily' }), null);
});
