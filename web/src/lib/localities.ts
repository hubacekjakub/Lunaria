export interface LocalityEntry {
  slug: string;
  label: string;
  shortName: string;
}

export const LOCALITIES: readonly LocalityEntry[] = [
  { slug: 'palava', label: 'Pálava (Děvičky & Děvín)', shortName: 'Pálava' },
  { slug: 'prague', label: 'Prague (Vyšehrad & Hradčany)', shortName: 'Prague' },
  { slug: 'trosky', label: 'Trosky (Český ráj)', shortName: 'Trosky' },
  { slug: 'landstejn', label: 'Hrad Landštejn', shortName: 'Hrad Landštejn' },
  { slug: 'jested', label: 'Ještěd (Liberec)', shortName: 'Ještěd' },
  { slug: 'karlstejn', label: 'Hrad Karlštejn', shortName: 'Karlštejn' },
  { slug: 'bezdez', label: 'Hrad Bezděz', shortName: 'Bezděz' },
  { slug: 'brno', label: 'Brno (Špilberk & Petrov)', shortName: 'Brno' },
  { slug: 'snezka', label: 'Sněžka (Krkonoše)', shortName: 'Sněžka' },
  { slug: 'praded', label: 'Praděd (Jeseníky)', shortName: 'Praděd' },
  { slug: 'lysahora', label: 'Lysá hora (Beskydy)', shortName: 'Lysá hora' },
  { slug: 'radhost', label: 'Radhošť (Beskydy)', shortName: 'Radhošť' },
  { slug: 'rip', label: 'Hora Říp (Rotunda)', shortName: 'Hora Říp' },
  { slug: 'hazmburk', label: 'Hrad Hazmburk', shortName: 'Hazmburk' },
  { slug: 'milesovka', label: 'Milešovka (České středohoří)', shortName: 'Milešovka' },
  { slug: 'kuneticka', label: 'Kunětická hora', shortName: 'Kunětická hora' },
  { slug: 'hluboka', label: 'Zámek Hluboká', shortName: 'Hluboká' },
  { slug: 'krumlov', label: 'Český Krumlov', shortName: 'Český Krumlov' },
  { slug: 'pernstyn', label: 'Hrad Pernštejn', shortName: 'Pernštejn' },
  { slug: 'bouzov', label: 'Hrad Bouzov', shortName: 'Bouzov' },
  { slug: 'buchlov', label: 'Hrad Buchlov (Chřiby)', shortName: 'Buchlov' },
  { slug: 'sovinec', label: 'Hrad Sovinec (Jeseníky)', shortName: 'Sovinec' },
];

export const VALID_SLUGS: ReadonlySet<string> = new Set(LOCALITIES.map((l) => l.slug));

export const LOCALITY_NAMES: Record<string, string> = Object.fromEntries(
  LOCALITIES.map((l) => [l.slug, l.shortName])
);
