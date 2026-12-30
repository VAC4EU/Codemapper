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

import { Component, computed, input, model, signal } from '@angular/core';
import {
  EMPTY_FILTER,
  Facet,
  Filter,
  isFilterActive,
  numFacetValues,
} from '../filter';

const NONE: string[] = [];

/** Filter rows by text and by facets, the latter in a menu */
@Component({
  selector: 'filter-card',
  templateUrl: './filter-card.component.html',
  styleUrls: ['./filter-card.component.scss'],
  standalone: false,
})
export class FilterCardComponent {
  filter = model<Filter>(EMPTY_FILTER);
  /** Plural noun of the rows */
  noun = input.required<string>();
  /** What the text is matched against */
  textLabel = input.required<string>();
  total = input<number | null>(null);
  filtered = input<number>(0);
  /** Evaluated when the menu opens */
  facets = input<() => Facet[]>(() => []);

  menuFacets = signal<Facet[]>([]);
  isActive = computed(() => isFilterActive(this.filter()));
  numFacetValues = computed(() => numFacetValues(this.filter()));

  openMenu() {
    this.menuFacets.set(this.facets()());
  }

  setText(text: string) {
    this.filter.update((filter) => ({ ...filter, text }));
  }

  selected(key: string): string[] {
    return this.filter().facets[key] ?? NONE;
  }

  setFacet(key: string, values: string[]) {
    this.filter.update((filter) => ({
      ...filter,
      facets: { ...filter.facets, [key]: values },
    }));
  }

  clearFacets() {
    this.filter.update((filter) => ({ ...filter, facets: {} }));
  }

  clear() {
    this.filter.set(EMPTY_FILTER);
  }
}
