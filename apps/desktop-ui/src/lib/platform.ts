export function isMacOsPlatform(): boolean {
  if (typeof navigator === 'undefined') return false;
  return /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent || '');
}

export function platformShortcut(macLabel: string, otherLabel: string): string {
  return isMacOsPlatform() ? macLabel : otherLabel;
}
