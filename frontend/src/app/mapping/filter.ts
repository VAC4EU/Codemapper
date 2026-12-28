// This file is part of CodeMapper.
//
// Copyright 2022-2024 VAC4EU - Vaccine monitoring Collaboration for Europe.
// Copyright 2017-2021 Erasmus Medical Center, Department of Medical Informatics.
//
// CodeMapper is free software: you can redistribute it and/or modify it under
// the terms of the GNU Affero General Public License as published by the Free
// Software Foundation, either version 3 of the License, or (at your option) any
// later version.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License for more
// details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <http://www.gnu.org/licenses/>.

import { CodeLinks, Codes, Tag, VocabularyOrders, codeView } from './mapping-data';

export interface FacetOption {
  value: string;
  label: string;
  tag?: Tag;
  class?: string;
}

/** A property to filter rows. A row matches if one of its values is selected */
export interface Facet {
  key: string;
  label: string;
  options: FacetOption[];
}

export interface Filter {
  text: string;
  facets: { [key: string]: string[] };
}

export const EMPTY_FILTER: Filter = { text: '', facets: {} };

export const TAGS_FACET = 'tags';

// MatChipListbox._selectValue skips chips whose value is `null`, so "no tag" is
// a sentinel value instead.
export const NO_TAG = ' no-tag';

/// Untagged rows occur as null, undefined or "" - map them all to null so that
/// they are comparable with the "no tag" entry of the filter.
export function canonicalTag(tag: Tag | null | undefined): Tag | null {
  return tag ? tag : null;
}

export function canonicalTags(tags: (Tag | null | undefined)[]): Tag[] {
  return Array.from(
    new Set(tags.map(canonicalTag).filter((tag) => tag != null)),
  ).sort();
}

export function tagValue(tag: Tag | null | undefined): string {
  return canonicalTag(tag) ?? NO_TAG;
}

export function tagsFacet(tags: Tag[]): Facet {
  return {
    key: TAGS_FACET,
    label: 'Tags',
    options: [
      { value: NO_TAG, label: 'no tag', class: 'no-tag' },
      ...tags.map((tag) => ({ value: tag, label: tag, tag })),
    ],
  };
}

export function numFacetValues(filter: Filter): number {
  return Object.values(filter.facets).reduce((n, vs) => n + vs.length, 0);
}

export function isFilterActive(filter: Filter): boolean {
  return filter.text.trim() != '' || numFacetValues(filter) > 0;
}

/// MatTableDataSource skips filtering when the filter string is empty, so the
/// whole filter is encoded here to also trigger on a facets-only filter.
export function filterKey(filter: Filter): string {
  return isFilterActive(filter) ? JSON.stringify(filter) : '';
}

export function matchesFilter(
  filter: Filter,
  haystack: string,
  values: { [key: string]: string | string[] | null | undefined },
): boolean {
  let text = filter.text.trim().toLowerCase();
  if (text != '' && !haystack.toLowerCase().includes(text)) return false;
  for (let [key, selected] of Object.entries(filter.facets)) {
    if (selected.length == 0) continue;
    let value = values[key];
    let rowValues = Array.isArray(value) ? value : value == null ? [] : [value];
    if (!rowValues.some((v) => selected.includes(v))) return false;
  }
  return true;
}

/// The tag values of a concept's own codes (across coding systems), so that
/// filtering a concept by tag considers every one of its codes rather than
/// only a single tag the codes happen to agree on. A concept with an
/// untagged code, or with no codes at all, is included in the "no tag" match.
export function conceptCodeTags(
  conceptCodes: CodeLinks,
  codes: Codes,
  orders: VocabularyOrders,
): string[] {
  let tags = new Set<string>();
  for (let vocId of Object.keys(conceptCodes)) {
    for (let [codeId, versions] of conceptCodes[vocId]) {
      let code = codes[vocId]?.[codeId];
      tags.add(tagValue(code && codeView(code, orders[vocId] ?? [], versions).tag));
    }
  }
  if (tags.size == 0) {
    tags.add(NO_TAG);
  }
  return Array.from(tags);
}
