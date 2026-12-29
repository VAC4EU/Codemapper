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

import { Input } from '@angular/core';
import { Component } from '@angular/core';
import { MappingMeta } from '../mapping-data';
import { MappingState } from '../mapping-state';
import { ApiService } from '../api.service';
import { MappingInfo, ProjectRole, RevisionInfo } from '../persistency.service';
import { MatDialog } from '@angular/material/dialog';
import { DownloadDialogComponent, IncludeDescendants } from '../download-dialog/download-dialog.component';
import { SummaryDialogComponent } from '../summary-dialog/summary-dialog.component';

@Component({
    selector: 'history',
    templateUrl: './history.component.html',
    styleUrls: ['./history.component.scss'],
    standalone: false
})
export class HistoryComponent {
  @Input({ required: true }) projectName! : string;
  @Input({ required: true }) state! : MappingState;
  @Input({ required: true }) info! : MappingInfo;
  @Input({ required: true }) meta! : MappingMeta;
  @Input({ required: true }) revisions! : RevisionInfo[];
  @Input({ required: true }) latestVersion! : number | null;
  @Input({ required: true }) projectRole : ProjectRole | null = null;
  @Input() userCanDownload : boolean = false;

  downloadVersion! : number;

  constructor(
    public apiService : ApiService,
    private dialog : MatDialog,
  ) { }

  firstLine(summary : string) : string {
    return summary.split('\n')[0] ?? ""
  }

  openSummaryDialog(revision : RevisionInfo) {
    this.dialog.open(SummaryDialogComponent, { data: { revision } });
  }

  openDownloadDialog(version : number) {
    let config = `${this.info.mappingShortkey}@${version}`;
    let data = {
      projectName: this.projectName,
      version,
      mappingConfigs: [config],
      includeDescendants: IncludeDescendants.PerMapping,
      mappings: { [config]: {name: this.info.mappingName, meta: this.meta}},
      vocabularies: this.state.mapping.vocabularies,
      tags: this.state.mapping.availableTags(),
    };
    this.dialog.open(DownloadDialogComponent, { data, disableClose: true })
  }

  selectedMappingConfig() {
    return `${this.info.mappingShortkey}@v${this.downloadVersion}`;
  }
}
