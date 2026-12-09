const { eq } = require('./harness');

// Engines with Intl must have its data: V8 without ICU's data throws "Internal error. Icu error"
// from every locale-aware call. QuickJS has no Intl, so there is nothing to check there.
if (typeof Intl !== 'undefined' && typeof Intl.Collator === 'function') {
  eq(['b', 'a', 'C'].sort((x, y) => x.localeCompare(y)), ['a', 'b', 'C'], 'localeCompare');
  eq('résumé'.localeCompare('resume', 'en', { sensitivity: 'base' }), 0, 'collation sensitivity');
  eq(new Intl.Collator('en').compare('a', 'b'), -1, 'Intl.Collator');
  eq((1234567.891).toLocaleString('en-US'), '1,234,567.891', 'Number toLocaleString');
  eq(new Intl.NumberFormat('de-DE', { style: 'currency', currency: 'EUR' }).format(12.5).replace(/\s/g, ' '), '12,50 €', 'currency');
  eq(new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', year: 'numeric', month: 'long', day: 'numeric' }).format(new Date(Date.UTC(2026, 11, 8))), 'December 8, 2026', 'DateTimeFormat');
  eq(new Intl.PluralRules('en').select(1), 'one', 'PluralRules');
  eq(new Intl.RelativeTimeFormat('en').format(-1, 'day'), '1 day ago', 'RelativeTimeFormat');
  eq('ǅ'.toLocaleLowerCase('en'), 'ǆ', 'toLocaleLowerCase');
  eq(typeof Intl.DateTimeFormat().resolvedOptions().timeZone, 'string', 'default time zone');
}
