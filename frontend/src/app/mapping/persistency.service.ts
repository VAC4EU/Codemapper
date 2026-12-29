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

import { Injectable } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { environment } from '../../../src/environments/environment';
import {
  MappingMeta,
  emptyMappingMeta,
  MappingData,
  mappingFromWire,
  mappingToWire,
} from './mapping-data';
import type { RawRevision } from './generated/RawRevision';
import type { RevisionInfo } from './generated/RevisionInfo';
import type { SaveRevision } from './generated/SaveRevision';
import { Observable, firstValueFrom, map } from 'rxjs';
import { User } from './auth.service';

export enum ProjectRole {
  Owner = 'Owner',
  Editor = 'Editor',
  Reviewer = 'Reviewer',
}

export function roleAtLeast(
  have: ProjectRole | null,
  need: ProjectRole
): boolean {
  if (have == null) {
    return false;
  } else {
    switch (need) {
      case ProjectRole.Owner:
        return have == ProjectRole.Owner;
      case ProjectRole.Editor:
        return have == ProjectRole.Owner || have == ProjectRole.Editor;
      case ProjectRole.Reviewer:
        return (
          have == ProjectRole.Owner ||
          have == ProjectRole.Editor ||
          have == ProjectRole.Reviewer
        );
    }
  }
}

export function roleDescription(role: ProjectRole | null, canEdit: boolean): string {
  let desc = role == null
    ? 'You are not a member of this folder'
    : `You are ${role.toLowerCase()} in this folder`;
  return canEdit ? desc : `${desc}, so you cannot edit`;
}

export function userCanEdit(role: ProjectRole | null): boolean {
  return roleAtLeast(role, ProjectRole.Editor);
}

export function userCanDownload(role: ProjectRole | null): boolean {
  return roleAtLeast(role, ProjectRole.Reviewer);
}

export function userCanCreate(role: ProjectRole | null): boolean {
  return roleAtLeast(role, ProjectRole.Owner);
}

export function userCanRename(role: ProjectRole | null): boolean {
  return roleAtLeast(role, ProjectRole.Owner);
}

export type ProjectsRole = { [key: string]: ProjectRole };

export type UserRole = {
  user: User;
  role: ProjectRole;
};

export interface MappingInfo {
  mappingShortkey: string | null; // null if not saved
  projectName: string;
  mappingName: string; // abbreviation
  status: string | null;
  meta: MappingMeta;
  description: string;
}

export function mappingNameFromInfo(info: MappingInfo): string {
  let parts = [info.meta.system, info.mappingName, info.meta.type].filter((p) => p != null);
  return parts.join('_');
}

export function emptyMappingInfo(): MappingInfo {
  return {
    mappingShortkey: null,
    projectName: '',
    mappingName: '',
    status: null,
    meta: emptyMappingMeta(),
    description: '',
  };
}

export type { RevisionInfo };

export type RevisionInfos = { [key: string]: RevisionInfo };

export interface ProjectInfo {
  name: string;
  role: ProjectRole;
}

function slugify(str: string) {
  return str
    .toLowerCase()
    .replace(/^\s+|\s+$/g, '')
    .replace(/[_ ]/g, '-')
    .replace(/[^a-z0-9-]/g, '')
    .replace(/-+/g, '-');
}

export function slugifyMappingInfo(info: MappingInfo): string {
  return `${slugify(info.projectName)}-${slugify(info.mappingName)}-${
    info.mappingShortkey
  }`;
}

export function mappingInfoLink(info: MappingInfo): string[] {
  return ['/mapping', slugifyMappingInfo(info)];
}

@Injectable({
  providedIn: 'root',
})
export class PersistencyService {
  private apiUrl: string = environment.apiUrl;

  constructor(private http: HttpClient) {}

  projectMappingInfos(project: string) {
    return this.http
      .get<MappingInfo[]>(this.apiUrl + `/projects/${project}/mappings`)
      .pipe(
        map((names) => {
          names.sort((a, b) =>
            a.mappingName
              .toLowerCase()
              .localeCompare(b.mappingName.toLowerCase())
          );
          return names;
        })
      );
  }

  projectLatestMappings(project: string): Observable<RevisionInfos> {
    return this.http.get<RevisionInfos>(
      this.apiUrl + `/projects/${project}/latest-mapping-revisions`
    );
  }

  mappingInfo(shortkey: string) {
    return this.http.get<MappingInfo>(this.apiUrl + `/mappings/${shortkey}/info`);
  }

  mappingMeta(shortkey: string) {
    return this.http.get<MappingMeta>(this.apiUrl + `/mappings/${shortkey}/meta`);
  }

  setMappingMeta(shortkey: string | null, meta: MappingMeta) {
    let url = `${this.apiUrl}/mappings/${shortkey}/meta`;
    return this.http.post<MappingMeta>(url, meta);
  }

  mappingDescription(shortkey: string) {
    return this.http.get<string>(this.apiUrl + `/mappings/${shortkey}/description`);
  }

  setMappingDescription(shortkey: string | null, description: string) {
    let url = `${this.apiUrl}/mappings/${shortkey}/description`;
    return this.http.post(url, description);
  }

  mappingInfoByOldName(projectName: string, mappingName: string) {
    return this.http.get<MappingInfo>(
      this.apiUrl + `/projects/${projectName}/mappings/${mappingName}/info-old-name`
    );
  }

  async createMapping(projectName: string, mappingName: string, meta: MappingMeta): Promise<string> {
    let url = this.apiUrl + `/mappings`;
    let shortkey = await firstValueFrom(this.http.post(url, { projectName, mappingName }, { responseType: 'text' as const }));
    await firstValueFrom(this.setMappingMeta(shortkey, meta));
    return shortkey;
  }

  async deleteMappings(shortkeys: string[]) {
    for (let shortkey of shortkeys) {
      let url = this.apiUrl + `/mappings/${shortkey}`;
      try {
        await firstValueFrom(this.http.delete<MappingInfo>(url));
      } catch (e) {
        let msg = `Could not delete mapping ${shortkey}`;
        console.error(msg, e);
        throw new Error(msg);
      }
    }
  }

  /// The latest revision, or a dummy revision with version 0 for mappings
  /// from the old CodeMapper that were not saved yet
  loadLatestRevisionMapping(shortkey: string): Observable<{
    info: RevisionInfo;
    mapping: MappingData;
  }> {
    return this.http
      .get<RawRevision>(this.apiUrl + `/mappings/${shortkey}/latest-revision`)
      .pipe(
        map(({ mapping, ...info }) => ({
          info,
          mapping: mappingFromWire(mapping),
        }))
      );
  }

  getProjectsRoles() {
    return this.http.get<ProjectsRole>(this.apiUrl + '/users/project-permissions');
  }

  getProjectRole(projectName: string) {
    return this.http.get<ProjectRole | null>(
      this.apiUrl + '/users/project-permission/' + projectName
    );
  }

  getRevisions(shortkey: string) {
    return this.http.get<RevisionInfo[]>(
      this.apiUrl + `/mappings/${shortkey}/revisions`
    );
  }

  saveRevision(shortkey: string, mapping: MappingData, summary: string) {
    let body: SaveRevision = { mapping: mappingToWire(mapping), summary };
    let url = this.apiUrl + `/mappings/${shortkey}/save-revision`;
    return this.http.post<RevisionInfo>(url, body);
  }

  mappingSetName(shortkey: string, newName: string) {
    let url = this.apiUrl + `/mappings/${shortkey}/name`;
    return this.http.post<number>(url, { name: newName });
  }
  projectUsers(projectName: string) {
    let url = this.apiUrl + `/projects/${projectName}/user-roles`;
    return this.http.get<UserRole[]>(url);
  }

  createProject(name: string): Observable<void> {
    let url = this.apiUrl + `/projects`;
    return this.http.post<void>(url, { name });
  }

  getProjects() {
    return this.http.get<ProjectInfo[]>(this.apiUrl + '/projects');
  }

  renameProject(projectName: string, newName: string): Observable<void> {
    let url = this.apiUrl + `/projects/${projectName}/name`;
    return this.http.post<void>(url, { name: newName });
  }

  deleteProject(projectName: string): Observable<void> {
    let url = this.apiUrl + `/projects/${projectName}`;
    return this.http.delete<void>(url);
  }

  allUsers() {
    return this.http.get<User[]>(this.apiUrl + '/users');
  }

  setUserRole(projectName: string, username: string, role: ProjectRole | null) {
    let url = this.apiUrl + '/projects/' + projectName + '/user-role';
    return this.http.post<void>(url, { username, role });
  }
  createUser(username: string, password: string, email: string) {
    let url = this.apiUrl + '/users';
    return this.http.post<void>(url, { username, password, email });
  }
  changePassword(username: string, password: string) {
    let url = this.apiUrl + '/users/password';
    return this.http.post<void>(url, { username, password });
  }
  setAdmin(username: string, isAdmin: boolean) {
    let url = this.apiUrl + '/users/admin';
    return this.http.post<void>(url, { username, isAdmin });
  }
}
