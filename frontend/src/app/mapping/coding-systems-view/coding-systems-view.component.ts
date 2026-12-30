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

import { AfterViewInit, Component, ViewChild } from '@angular/core';
import { MatSnackBar } from '@angular/material/snack-bar';
import { MatSort } from '@angular/material/sort';
import { MatTableDataSource } from '@angular/material/table';
import { ApiService } from '../api.service';
import { openCsv } from '../download-dialog/download-dialog.component';
import { formatOrigin } from '../remap';

interface CodingSystem {
  name : string;
  version : string;
  description : string;
  origin : string;
}

@Component({
    selector: 'app-coding-systems-view',
    templateUrl: './coding-systems-view.component.html',
    styleUrls: ['./coding-systems-view.component.scss'],
    standalone: false
})
export class CodingSystemsViewComponent implements AfterViewInit {
  readonly columns : (keyof CodingSystem)[] = ['name', 'version', 'description', 'origin'];
  readonly displayedColumns : string[] = [...this.columns, 'download'];
  readonly downloads = ['codes', 'hierarchy', 'concepts'] as const;
  readonly codingSystems = new MatTableDataSource<CodingSystem>();
  @ViewChild(MatSort) sort! : MatSort;

  constructor(
    readonly api : ApiService,
    snackbar : MatSnackBar,
  ) {
    api.serverVocabularies().subscribe({
      next: (vocabularies) => {
        this.codingSystems.data = Object.entries(vocabularies)
          .sort(([id1], [id2]) => id1.localeCompare(id2))
          .flatMap(([id, { description, versions }]) =>
            versions.map((version) => ({
              name: id,
              version: version.version,
              description: description ?? '',
              origin: (version.origin === 'non-umls' ? 'Non-UMLS, ' : '') + formatOrigin(version),
            })));
      },
      error: (err) => snackbar.open("Could not load coding systems: " + err.message, "Ok"),
    });
  }

  ngAfterViewInit() {
    this.codingSystems.sort = this.sort;
  }

  /** In the order of the table */
  downloadCsv() {
    let rows = this.codingSystems.sortData([...this.codingSystems.data], this.sort);
    let lines = [
      this.columns.join(','),
      ...rows.map((row) =>
        this.columns.map((column) => `"${row[column].replaceAll('"', '""')}"`).join(',')),
    ];
    openCsv(lines.join('\n') + '\n', 'coding-systems.csv');
  }
}
