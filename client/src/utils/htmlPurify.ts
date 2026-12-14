import DOMPurify from 'dompurify';

export const PURIFY_CONFIG = { ADD_ATTR: ['style'], FORBID_ATTR: ['href', 'srcset', 'ping'] };

export function purifyHtml(html: string): string {
  if (DOMPurify.isSupported !== true) return '';
  return DOMPurify.sanitize(html, PURIFY_CONFIG);
}
