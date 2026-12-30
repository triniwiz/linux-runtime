const { eq } = require('../harness');

// run with TZ=America/New_York, in English and in German
const date = new Date(Date.UTC(2026, 6, 1, 20));
const plain = (s) => s.replace(/\s/g, ' ');

eq([0, 6].map((month) => new Date(2026, month, 1).getTimezoneOffset()), [300, 240], 'daylight saving time');
eq(date.toString(), 'Wed Jul 01 2026 16:00:00 GMT-0400 (Eastern Daylight Time)', 'Date toString');
eq(plain(date.toLocaleString()), '7/1/2026, 4:00:00 PM', 'Date toLocaleString');
eq(date.toLocaleDateString('de', { dateStyle: 'long' }), 'July 1, 2026', 'other languages are English');
eq(date.toLocaleDateString('en-GB', { dateStyle: 'long' }), '1 July 2026', 'English regions');
eq(new Intl.DateTimeFormat('en-u-ca-hebrew', { dateStyle: 'long' }).format(date), '16 Tamuz 5786', 'calendars');
eq(new Intl.DateTimeFormat().resolvedOptions().locale, 'en-US', 'default locale');
eq(Intl.DateTimeFormat.supportedLocalesOf(['en', 'de']), ['en'], 'supported locales');
eq((1234.5).toLocaleString(), '1,234.5', 'Number toLocaleString');
eq(['b', 'a', 'C'].sort((x, y) => x.localeCompare(y)), ['a', 'b', 'C'], 'localeCompare');
eq(new Intl.PluralRules('en', { type: 'ordinal' }).select(2), 'two', 'PluralRules');
eq(new Intl.ListFormat('en').format(['a', 'b']), 'a and b', 'ListFormat');
eq([...new Intl.Segmenter('en', { granularity: 'word' }).segment('Hello world')].length, 3, 'Segmenter');
eq(Temporal.Instant.from('2026-07-01T20:00Z').toZonedDateTimeISO('America/New_York').toString(), '2026-07-01T16:00:00-04:00[America/New_York]', 'Temporal time zones');
