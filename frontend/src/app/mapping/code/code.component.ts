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

import { Component, Input, OnChanges } from '@angular/core';
import { CodeView } from '../mapping-data';
import { joinFragment, navigateHref } from '../navigate';

@Component({
    selector: 'mapping-code',
    templateUrl: './code.component.html',
    styleUrls: ['./code.component.scss'],
    standalone: false
})
export class CodeComponent implements OnChanges {
  @Input({required: true}) code!: CodeView;
  @Input() showTagIndication: boolean = false;
  @Input() showTerm: boolean = true;
  @Input() showNavigate: boolean = false;
  @Input() vocId: string | null = null;

  navFragment: string | null = null;
  navHref: string | null = null;
  title: string | null = null;

  ngOnChanges() {
    this.title = codeTitle(this.code);
    if (this.showNavigate && this.vocId) {
      this.navFragment = joinFragment('codes', this.vocId, this.code.id);
      this.navHref = navigateHref(this.navFragment);
    } else {
      this.navFragment = null;
      this.navHref = null;
    }
  }
}

/** The latest term, then the properties, e.g. `"Mild…": obsolete`, or a line
 * of properties per versions with the same, e.g. `"Mild…"\n2019: –\n1998:
 * obsolete`. Properties are listed without the defaults preferred and active,
 * followed by the code's term in the concept if it is another, as for codes in
 * a concept through a target code. */
function codeTitle(code: CodeView): string | null {
  if (code.status.length == 0) return null;
  let links = new Map(code.links.map(({ version, link }) => [version, link]));
  let groups = new Map<string, string[]>();
  for (let s of code.status) {
    let link = links.get(s.version);
    let props: string[] = [];
    if (code.custom) props.push('custom');
    else {
      if (s.termType != 'preferred') props.push(formatTermType(s.termType));
      if (s.status != 'active') props.push(s.status);
    }
    let concept = link?.term != null && link.term != s.term ? link : null;
    let conceptProps: string[] = [];
    if (concept && concept.termType != 'preferred')
      conceptProps.push(formatTermType(concept.termType));
    if (link?.retired) (concept ? conceptProps : props).push('retired');
    if (concept) props.push(`in the concept as "${concept.term}"` + formatProps(conceptProps));
    let desc = props.join(', ');
    let versions = groups.get(desc);
    if (versions === undefined) groups.set(desc, [s.version]);
    else versions.push(s.version);
  }
  let term = `"${code.term}"`;
  if (groups.size == 1) {
    let [desc] = groups.keys();
    return desc ? `${term}: ${desc}` : term;
  }
  let lines = Array.from(groups, ([desc, versions]) => `${versions.join(', ')}: ${desc || '–'}`);
  return [term, ...lines].join('\n');
}

function formatProps(props: string[]): string {
  return props.length ? ` (${props.join(', ')})` : '';
}

function formatTermType(termType: string | null): string {
  return termType?.replace('-', ' ') ?? 'unknown';
}
